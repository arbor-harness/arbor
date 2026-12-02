//! Workers that run on another provider than their team's.
//!
//! A team's workers are sub-agents of the architect's own CLI, which is why a team has one
//! provider. A worker set to run on another is not that: the application starts it as an agent
//! of its own, on its provider, when the architect hands it a task through one of the
//! application's tools, and gives the architect its report when it is done. That is how a
//! Claude architect gets a Gemini reviewer, or a Codex one a Claude explorer.
//!
//! To the session it is a worker like the rest: [`seen_as`] turns what such an agent reports
//! into what a sub-agent of the architect's would have reported, so it has its place in the
//! tree, a terminal of its own, and its step along the team's stages.

use crate::agent::Role;
use crate::event::{AgentEvent, PermissionRequest};

/// The tool an architect hands such a worker a task with.
pub const TOOL: &str = "hand_to_worker";

/// How long one task may take before the architect is told the worker did not finish.
pub const DEADLINE_SECS: u64 = 45 * 60;

/// How many of a feature's outside workers may be at work at once.
pub const AT_ONCE: usize = 4;

/// What an architect is told about the workers of its team that run elsewhere, each with the
/// provider it runs on as people call it. `None` when there are none.
pub fn brief(workers: &[(Role, String)]) -> Option<String> {
    if workers.is_empty() {
        return None;
    }
    let mut brief = format!(
        "Some workers of your team do not run in your own CLI but on another provider, so you \
         cannot start them the way you start the others. To give one a task, call the {TOOL} \
         tool of the arbor tools with its name and a brief that is complete in itself: it sees \
         nothing but that brief and its own standing instructions. The call returns its report \
         when it has finished, which can take minutes; to have several at work at once, make \
         the calls together. They work in the same folder as you. Wherever your stages or \
         instructions name one of these workers, this is how to use it.\n\nThese workers:\n"
    );
    for (role, on) in workers {
        brief.push_str(&format!(
            "- {} (runs on {on}): {}\n",
            role.name,
            role.description.trim()
        ));
    }
    Some(brief)
}

/// What `event`, reported by the agent that is the outside worker `worker`, is to the session
/// that worker belongs to: the same thing from a sub-agent of that name. `None` for what only
/// concerns the agent's own process, such as its turn beginning and ending, which whoever runs
/// it deals with.
pub fn seen_as(worker: &str, event: AgentEvent) -> Option<AgentEvent> {
    // Everything it names is its own, and must not be taken for the architect's or another
    // worker's of the same name.
    let own = |id: &str| format!("{worker}:{id}");
    let under = |parent: Option<String>| Some(parent.map_or_else(|| worker.to_owned(), |p| own(&p)));
    Some(match event {
        AgentEvent::TextDelta { item, kind, text, parent } => AgentEvent::TextDelta {
            item: own(&item),
            kind,
            text,
            parent: under(parent),
        },
        AgentEvent::Text { item, kind, text, parent } => AgentEvent::Text {
            item: own(&item),
            kind,
            text,
            parent: under(parent),
        },
        AgentEvent::ToolCall { id, name, summary, input, parent } => AgentEvent::ToolCall {
            id: own(&id),
            name,
            summary,
            input,
            parent: under(parent),
        },
        AgentEvent::ToolResult { id, output, is_error } => AgentEvent::ToolResult {
            id: own(&id),
            output,
            is_error,
        },
        AgentEvent::PermissionRequest(request) => AgentEvent::PermissionRequest(PermissionRequest {
            id: own(&request.id),
            tool_call_id: request.tool_call_id.as_deref().map(own),
            ..request
        }),
        AgentEvent::PermissionCancelled { id } => AgentEvent::PermissionCancelled { id: own(&id) },
        // What it runs on and what it is doing are news of the worker itself.
        AgentEvent::SessionStarted(info) => AgentEvent::SubagentProgress {
            id: worker.to_owned(),
            activity: None,
            model: info.model,
            tokens: None,
            tool_uses: None,
        },
        AgentEvent::Activity(activity @ Some(_)) => AgentEvent::SubagentProgress {
            id: worker.to_owned(),
            activity,
            model: None,
            tokens: None,
            tool_uses: None,
        },
        // Workers of its own are workers under it.
        AgentEvent::SubagentStarted { id, parent, role, title, task, model } => {
            AgentEvent::SubagentStarted {
                id: own(&id),
                parent: under(parent),
                role,
                title,
                task,
                model,
            }
        }
        AgentEvent::SubagentProgress { id, activity, model, tokens, tool_uses } => {
            AgentEvent::SubagentProgress {
                id: own(&id),
                activity,
                model,
                tokens,
                tool_uses,
            }
        }
        AgentEvent::SubagentFinished { id, outcome } => AgentEvent::SubagentFinished {
            id: own(&id),
            outcome,
        },
        AgentEvent::Notice { level, text } => AgentEvent::Notice {
            level,
            text: format!("{worker}: {text}"),
        },
        // Its turns, its process, its provider's limits and its headline are not the
        // session's: the session has one architect, and it is not this agent.
        AgentEvent::Activity(None)
        | AgentEvent::TurnStarted
        | AgentEvent::TurnFinished(_)
        | AgentEvent::Exited { .. }
        | AgentEvent::RateLimit(_)
        | AgentEvent::Headline { .. } => return None,
    })
}

/// The request `id` as the worker's own agent knows it, from how the session knows it.
pub fn own_id<'a>(worker: &str, id: &'a str) -> &'a str {
    id.strip_prefix(worker)
        .and_then(|rest| rest.strip_prefix(':'))
        .unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{SubagentOutcome, TextKind};

    #[test]
    fn what_an_outside_worker_does_reads_as_a_sub_agents_work() {
        let seen = |event| seen_as("outside-1", event);
        assert_eq!(
            seen(AgentEvent::Text {
                item: "m1".into(),
                kind: TextKind::Assistant,
                text: "Done.".into(),
                parent: None,
            }),
            Some(AgentEvent::Text {
                item: "outside-1:m1".into(),
                kind: TextKind::Assistant,
                text: "Done.".into(),
                parent: Some("outside-1".into()),
            })
        );
        // A call and its result keep finding each other, and its request the call.
        let Some(AgentEvent::ToolCall { id, parent, .. }) = seen(AgentEvent::ToolCall {
            id: "t1".into(),
            name: "Edit".into(),
            summary: "a.rs".into(),
            input: serde_json::Value::Null,
            parent: None,
        }) else {
            panic!("a tool call stays one");
        };
        assert_eq!((id.as_str(), parent.as_deref()), ("outside-1:t1", Some("outside-1")));
        let Some(AgentEvent::PermissionRequest(request)) =
            seen(AgentEvent::PermissionRequest(PermissionRequest {
                id: "req".into(),
                tool: "Edit".into(),
                tool_call_id: Some("t1".into()),
                summary: "a.rs".into(),
                detail: "a.rs".into(),
            }))
        else {
            panic!("a request stays one");
        };
        assert_eq!(request.id, "outside-1:req");
        assert_eq!(request.tool_call_id.as_deref(), Some("outside-1:t1"));
        assert_eq!(own_id("outside-1", &request.id), "req");
        assert_eq!(own_id("outside-1", "other"), "other");

        // A worker of its own hangs under it.
        let Some(AgentEvent::SubagentStarted { id, parent, .. }) = seen(AgentEvent::SubagentStarted {
            id: "s1".into(),
            parent: None,
            role: None,
            title: "Look".into(),
            task: None,
            model: None,
        }) else {
            panic!("a sub-agent stays one");
        };
        assert_eq!((id.as_str(), parent.as_deref()), ("outside-1:s1", Some("outside-1")));
        assert_eq!(
            seen(AgentEvent::SubagentFinished {
                id: "s1".into(),
                outcome: SubagentOutcome::Completed
            }),
            Some(AgentEvent::SubagentFinished {
                id: "outside-1:s1".into(),
                outcome: SubagentOutcome::Completed
            })
        );
        // Its own turns and process are for whoever runs it.
        assert_eq!(seen(AgentEvent::TurnStarted), None);
        assert_eq!(seen(AgentEvent::Exited { code: Some(0) }), None);
    }

    #[test]
    fn the_architect_is_told_how_to_use_them() {
        let role = Role {
            name: "reviewer".into(),
            description: "Reviews a change. ".into(),
            instructions: String::new(),
            model: None,
            effort: None,
            runs_on: Some("gemini".into()),
        };
        let told = brief(&[(role, "Gemini".to_owned())]).unwrap();
        assert!(told.contains("call the hand_to_worker tool"));
        assert!(told.ends_with("- reviewer (runs on Gemini): Reviews a change.\n"));
        assert_eq!(brief(&[]), None);
    }
}
