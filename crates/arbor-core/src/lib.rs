//! Arbor without an interface.
//!
//! - [`event`]: what an agent can report, whichever CLI is behind it.
//! - [`agent`]: how an agent is started and controlled.
//! - [`claude`]: the adapter that drives the Claude Code CLI.
//! - [`codex`]: the adapter that drives the Codex CLI.
//! - [`gemini`]: the adapter that drives Gemini, through the Antigravity CLI.
//! - [`transcript`]: the conversation with one agent, built from those events.
//! - [`tree`]: the agents working on one job, each with its own transcript.
//! - [`run`]: one session: its tree, whether it is working, what it is blocked on.
//! - [`board`]: the Kanban board of features and the team designed for each.
//! - [`changes`]: what changed in a feature's folder, read from git, to be reviewed.
//! - [`plan`]: the order a team works in, and following a team through it.
//! - [`library`]: agents designed once and kept with the board, to use in any feature.
//! - [`local`]: models on the person's own computer, given a feature's small tasks.
//! - [`raise`]: giving a worker more to think with when its task is beyond it.
//! - [`document`]: reading a Markdown file an agent wrote, to be shown formatted.
//! - [`images`]: the images and other files a person puts in with what they say, kept as files.
//! - [`pictures`]: the pictures in a file that is not one: a PDF's pages, a document's images.
//! - [`schedule`]: questions put to a session on a timer.
//! - [`servers`]: tool servers the person set up for every agent to use, whichever CLI runs it.
//! - `signin`: running a CLI's own sign-in for the person.
//! - `oauth`: signing in to a tool server in the person's browser.
//! - `relay`: how agents reach a tool server the person signed in to.
//! - [`suggest`]: having the architect propose its own team for a feature.
//! - [`shipped`]: the commits and pull requests a feature's agents shipped, as links.
//! - [`spend`]: what a feature's agents used, split by agent and by model.
//! - [`history`]: what every session's agents did, kept on disk as it happens.
//! - [`unattended`]: one task run with nobody there, for programs that measure coding agents.
//! - [`hub`]: all of the above as one running application that interfaces send commands to
//!   and receive updates from.
//!
//! Nothing here knows how it is displayed. The desktop window, the browser mode and the
//! terminal interface are all clients of the same code.

pub mod agent;
pub mod board;
pub mod changes;
pub mod claude;
pub mod codex;
pub mod document;
pub mod event;
pub mod fold;
pub mod forward;
pub mod gemini;
pub mod goal;
pub mod history;
pub mod hub;
pub mod images;
pub mod library;
pub mod links;
pub mod local;
mod oauth;
pub mod outside;
pub mod own_copy;
pub mod pictures;
pub mod plan;
mod process;
pub mod raise;
mod relay;
pub mod run;
pub mod schedule;
pub mod servers;
pub mod sheets;
pub mod shipped;
mod signin;
pub mod spend;
pub mod suggest;
pub mod terse;
mod tools;
pub mod transcript;
pub mod tree;
pub mod unattended;
pub mod watch;
mod wire;
pub mod workflow;

pub use agent::{
    AgentCommand, AgentController, AgentHandle, AgentSpec, ModelChoice, PermissionMode,
    PermissionSwitch, Provider, ProviderInfo, ProviderStatus, Role, ServerReport, SignIn,
    SignInCommand, SpawnError, Stage, ToolServer, Transport,
};
pub use event::AgentEvent;
pub use transcript::Transcript;
pub use tree::AgentTree;
