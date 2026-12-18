//! Provider-neutral events.
//!
//! Every adapter (Claude Code, Codex and Gemini) translates its CLI's own wire
//! format into these, so nothing above the adapter layer ever sees provider-specific JSON.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One thing that happened in a running agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AgentEvent {
    /// The agent reported (or re-reported with changes) what session it is running.
    SessionStarted(SessionInfo),
    /// The agent began working on a turn.
    TurnStarted,
    /// A streamed chunk of output. Chunks sharing an `item` belong to the same block.
    TextDelta {
        item: String,
        kind: TextKind,
        text: String,
        /// Set when a sub-agent is the one streaming: the id it was announced with.
        parent: Option<String>,
    },
    /// A complete block of output. Replaces any deltas already received for `item`.
    Text {
        item: String,
        kind: TextKind,
        text: String,
        /// Set when a sub-agent produced this: the id it was announced with.
        parent: Option<String>,
    },
    /// The agent invoked a tool.
    ToolCall {
        id: String,
        name: String,
        /// One line describing the call, e.g. the shell command or the file path.
        summary: String,
        input: Value,
        parent: Option<String>,
    },
    /// A tool finished.
    ToolResult {
        id: String,
        output: String,
        is_error: bool,
    },
    /// The agent is blocked until someone answers with `AgentCommand::Permission`.
    PermissionRequest(PermissionRequest),
    /// The agent withdrew a permission request (for example because it was interrupted).
    PermissionCancelled { id: String },
    /// Short description of what the agent is doing right now; `None` clears it.
    Activity(Option<String>),
    /// What the agent has left running behind its turns, such as a command or a watch on
    /// one, each by its description. All of it, every time it changes.
    Background(Vec<String>),
    /// The agent asked to be woken in this many seconds to look at something again. `None`
    /// when it called that off.
    Wakeup(Option<u64>),
    /// The agent's own one-line summary of where a turn ended up.
    Headline {
        text: String,
        needs_action: Option<String>,
    },
    /// The agent started a worker of its own: a sub-agent running inside the same process.
    /// Everything that worker produces carries this `id` as its `parent`.
    SubagentStarted {
        id: String,
        /// The sub-agent that started it; `None` when the agent itself did.
        parent: Option<String>,
        /// The kind of worker, such as a role from the team.
        role: Option<String>,
        /// A few words on what it was asked to do.
        title: String,
        /// The full brief it was given.
        task: Option<String>,
        model: Option<String>,
    },
    /// Something new is known about a sub-agent. Fields that are `None` are unchanged.
    SubagentProgress {
        id: String,
        activity: Option<String>,
        model: Option<String>,
        tokens: Option<u64>,
        tool_uses: Option<u64>,
    },
    /// The session a worker runs in with its own provider, where it has one: a worker
    /// outside the architect's CLI. Its provider's log of what it used is found by this.
    SubagentSession { id: String, session: String },
    /// What a worker with a session of its own used in a turn of it: read fresh, read back
    /// from the cache and written out, and what its CLI says that cost, where it says.
    SubagentUsed {
        id: String,
        input: u64,
        cache_read: u64,
        output: u64,
        cost_usd: Option<f64>,
    },
    SubagentFinished {
        id: String,
        outcome: SubagentOutcome,
    },
    /// Subscription usage as reported by the provider.
    RateLimit(RateLimit),
    /// Something worth showing that is not part of the conversation.
    Notice { level: NoticeLevel, text: String },
    /// The turn ended and the agent is waiting for input again.
    TurnFinished(TurnSummary),
    /// The agent process is gone. Always the last event.
    Exited { code: Option<i32> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    Assistant,
    Reasoning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentOutcome {
    Completed,
    Failed,
    /// Ended without finishing: interrupted, killed, or its turn ended under it.
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// The provider's own session id, usable to resume the conversation later.
    pub session_id: String,
    pub model: Option<String>,
    pub cwd: Option<String>,
    pub permission_mode: Option<String>,
    pub auth: Auth,
    pub provider_version: Option<String>,
}

/// How the provider CLI is authenticating, which decides who pays for the tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "source", rename_all = "snake_case")]
pub enum Auth {
    /// The CLI's own login: the user's subscription.
    Login,
    /// An API key from the named source: billed per token.
    ApiKey(String),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRequest {
    /// Pass this back in `AgentCommand::Permission`.
    pub id: String,
    pub tool: String,
    /// The tool call this request is about, when the provider says.
    pub tool_call_id: Option<String>,
    pub summary: String,
    /// Multi-line description of exactly what would run, for the person approving.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateLimit {
    /// e.g. "allowed", "allowed_warning", "rejected".
    pub status: Option<String>,
    pub windows: Vec<RateWindow>,
}

impl RateLimit {
    /// Keeps the windows `previous` knew that this report leaves out and that have not
    /// reset yet. A provider does not name every window every time: Claude reports the
    /// Fable limit only after a reply from that model, so a report from another session
    /// would otherwise make it vanish.
    pub fn carry_over(&mut self, previous: &RateLimit, now_s: i64) {
        for window in &previous.windows {
            let current = window.resets_at.is_some_and(|at| at > now_s);
            if current && !self.windows.iter().any(|w| w.name == window.name) {
                self.windows.push(window.clone());
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateWindow {
    /// Provider's name for the window, e.g. "five_hour". Claude's limit on its top model
    /// alone, Fable, is "seven_day_overage_included".
    pub name: String,
    /// Fraction of the window used, 0.0 to 1.0, when the provider reports it.
    pub utilization: Option<f64>,
    /// Unix seconds.
    pub resets_at: Option<i64>,
    /// What to call the window, for one the interface has no words of its own for: a limit
    /// on one model, or on one group of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The models the window covers, when they are not the provider's own: Antigravity keeps
    /// a limit for the Claude models it can run, apart from the one for Gemini's. Such a
    /// window is not shown unless the person asks for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnSummary {
    pub outcome: TurnOutcome,
    pub duration_ms: Option<u64>,
    /// What the session has cost so far at API list prices. On a subscription this is
    /// informational only; nothing is billed per token.
    pub session_cost_usd: Option<f64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// How much of what was read came back from the provider's cache, where it says.
    #[serde(default)]
    pub cache_read_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed,
    Interrupted,
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(name: &str, resets_at: Option<i64>) -> RateWindow {
        RateWindow {
            name: name.into(),
            utilization: Some(0.5),
            resets_at,
            label: None,
            group: None,
        }
    }

    #[test]
    fn a_report_keeps_the_windows_it_leaves_out_until_they_reset() {
        let previous = RateLimit {
            status: None,
            windows: vec![
                window("five_hour", Some(50)),
                window("seven_day", Some(200)),
                window("seven_day_overage_included", Some(200)),
                window("undated", None),
            ],
        };
        let mut limit = RateLimit {
            status: None,
            windows: vec![RateWindow {
                utilization: Some(0.9),
                ..window("seven_day", Some(200))
            }],
        };
        limit.carry_over(&previous, 100);
        // The five-hour window has reset and the undated one may have: neither is kept.
        assert_eq!(
            limit.windows,
            vec![
                RateWindow {
                    utilization: Some(0.9),
                    ..window("seven_day", Some(200))
                },
                window("seven_day_overage_included", Some(200)),
            ]
        );
    }
}
