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

use crate::agent::{ModelChoice, Role};
use crate::event::{AgentEvent, PermissionRequest};

/// The tool an architect hands such a worker a task with.
pub const TOOL: &str = "hand_to_worker";

/// The tool an architect that was given no team lays the rest of its work out with: a team
/// and the stages it works in, which its agents are then started again as.
pub const LAY_OUT: &str = "lay_out_work";

/// How long one task may take before the architect is told the worker did not finish.
pub const DEADLINE_SECS: u64 = 45 * 60;

/// How many workers the architect of a feature may have at work this way at once.
pub const AT_ONCE: usize = 4;

/// How many helpers one worker or sub-agent may have at work at once.
pub const UNDER_A_WORKER: usize = 2;

/// How many there may be at work at once for one feature, whoever brought them in.
pub const IN_ALL: usize = 8;

/// How far below the architect such a worker may be: its worker's helper, and no further.
pub const DEEPEST: usize = 2;

/// What a worker the application runs is told about bringing in helpers of its own, on the
/// `providers` that are ready for work.
pub fn for_a_worker(providers: &[&str]) -> String {
    let there: Vec<String> = providers.iter().map(|id| format!("`{id}`")).collect();
    format!(
        "Help of your own. Most tasks need none, and a helper starts knowing nothing. When a \
         piece of your task is large, stands by itself and can be spelled out, you may hand it \
         to a helper: call the {TOOL} tool of the arbor tools with `provider` (one of {}), with \
         `model` unless its usual one will do, with a name for it in `worker`, and with a brief \
         in `task` that is complete in itself. The call returns its report when it has \
         finished. To have helpers work side by side, make the calls together: up to \
         {UNDER_A_WORKER} at once. A helper brings in none of its own. Check what comes back \
         before relying on it.",
        there.join(", ")
    )
}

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

/// What a local model that leads a team is told about its workers, each with what it runs on
/// as people call it. All of them are reached the same way, since it has no CLI to start any
/// with. `None` when there are none.
pub fn for_a_lead(workers: &[(Role, String)]) -> Option<String> {
    if workers.is_empty() {
        return None;
    }
    let mut brief = format!(
        "Your workers. To give one a task, call the {TOOL} tool with its name in `worker` and a \
         brief in `task` that is complete in itself: it sees nothing but that brief and its own \
         standing instructions. The call returns its report when it has finished, which can \
         take minutes. They work in the same folder as you. Wherever your stages or \
         instructions name one of these workers, this is how to use it.\n\nYour workers:\n"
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

/// Somewhere a helper could run: a CLI, as people call it, and the models it offers.
pub struct Offered {
    /// What to give as `provider`.
    pub id: String,
    pub label: String,
    pub models: Vec<ModelChoice>,
}

/// The most models of one CLI that an architect is read out.
const MODELS_TOLD: usize = 8;

fn models_told(models: &[ModelChoice]) -> String {
    let mut list = String::new();
    for model in models.iter().take(MODELS_TOLD) {
        list.push_str(&format!("  - `{}`", model.id));
        if model.label.trim() != model.id {
            list.push_str(&format!(" ({})", model.label.trim()));
        }
        if let Some(note) = model
            .note
            .as_deref()
            .map(|note| note.trim().trim_end_matches('.'))
            && !note.is_empty()
        {
            list.push_str(&format!(": {note}"));
        }
        if model.default {
            list.push_str(". Its usual one");
        }
        list.push_str(".\n");
    }
    list
}

/// What an architect that was given no team is told about the help it can bring in, and what
/// the person wants of it: to spend less, which a helper does only for a piece big enough to
/// be worth its own cost, so it is told when to do the work itself as well. `runs_on` is the model the architect runs on, when
/// that is known. `own` is the other models of its own CLI that a helper of that CLI can be
/// started on, empty when its helpers run on whatever it runs on. `others` is the CLIs besides
/// its own that are ready for work. `local` says whether it is also told of local models.
/// `lay_out` says whether it may lay the rest of the work out as a team in stages, with
/// [`LAY_OUT`]: then it is told to look first, only far enough to judge the size of the work,
/// and to choose between finishing alone, handing a piece on, and laying the rest out.
/// `None` when there is nothing cheaper or other than itself to bring in.
pub fn on_your_own(
    runs_on: Option<&str>,
    own: &[ModelChoice],
    others: &[Offered],
    local: bool,
    lay_out: bool,
) -> Option<String> {
    if own.is_empty() && others.is_empty() {
        return None;
    }
    let mut brief = String::from(
        "Help you can bring in. The person set up no team for this work and leaves it to you \
         what help it needs, if any. What they want of that help is to spend less of their \
         subscriptions, and a helper spends less only when the piece it takes is big enough. \
         You are the most costly thing at work here: every file you read and every command \
         whose output you read is paid for at your price. But a helper is not free: it starts \
         knowing nothing and reads its own way in, and you pay for the brief you write, the \
         report you read and the mending of what it got wrong. So weigh each piece.",
    );
    if lay_out {
        brief.push_str(
            "\n\nLook first, and only enough to judge the size of the work: what is asked, \
             and the few files that show how much there is to it. Then choose one of three. \
             Finish it yourself, which is the usual choice. Hand a piece of it to a helper. Or \
             lay the rest of it out as a team that works in stages.",
        );
    }
    brief.push_str(
        "\n\nDo it \
         yourself when it is small, or when you already hold what it needs: an answer to a \
         question, a lookup whose place you know, a change to a file or two, a fix you have \
         already worked out, anything of a few steps. Most small requests need no helper at \
         all, and bringing one in for them is the costly way.\n\nHand a piece on when it is \
         large and you can spell it out: finding out how an unfamiliar part of the code works \
         across many files, a wide or repetitive change, the tests for a module, a review of a \
         substantial finished change. Keep the thinking yourself: understand the request, plan \
         the work, decide, and check what comes back. Run pieces that do not depend on each \
         other at once, but do not split work up to have more helpers. A helper sees nothing \
         but the brief you write, so make it complete. ",
    );
    brief.push_str(crate::forward::ALONE);
    if lay_out {
        brief.push_str(&format!(
            "\n\nLay the rest out only when the work is large and a wrong result would be \
             costly. Stages give such work an order the person can see, a review that has to \
             see the final work, and a limit on how often it is sent back. They cost your \
             agents being started again and a brief for every worker, which nothing small is \
             worth. To do it, call the {LAY_OUT} tool of the arbor tools (look it up by that \
             name if it is not among your tools yet) with one of the person's workflows by \
             its name, or with workers and stages of your own, and then end your turn: Arbor \
             starts your agents again as that team in this same conversation, and tells you \
             when it is there. Lay out only what is left to do, so that no stage repeats what \
             you have already found out, and give what you found in `learned`, which every \
             worker is handed. Put cheaper models than yours on the workers. Not while a \
             helper is still at work."
        ));
    }
    brief.push_str("\n\nWhat there is, cheapest first:\n");
    if local {
        brief.push_str(
            "- A local model, which costs nothing, for the chores described further down.\n",
        );
    }
    if !own.is_empty() {
        brief.push_str(&format!(
            "- A helper of your own CLI on a cheaper model than {}, for looking things up, \
             changes you can spell out, tests and reviews. Start it the way your CLI starts a \
             sub-agent, with its model set. The models there are, in your CLI's own words:\n{}",
            runs_on.map_or_else(|| "yours".to_owned(), |model| format!("yours (`{model}`)")),
            models_told(own),
        ));
    }
    for other in others {
        brief.push_str(&format!(
            "- A worker on {} (`{}`), which spends another subscription than yours. Good for \
             a second pair of eyes, such as a review by a model that did not write the \
             change, and for a self-contained piece of the work when yours is the costlier. \
             Its models:\n{}",
            other.label,
            other.id,
            models_told(&other.models),
        ));
    }
    if !others.is_empty() {
        brief.push_str(&format!(
            "To use a worker on another provider, call the {TOOL} tool of the arbor tools (look \
             it up by that name if it is not among your tools yet) with `provider`, with \
             `model` unless its usual one will do, with a name for it in `worker` that says \
             what it is for, such as reviewer, and with a brief in `task` that is complete in \
             itself. It works in the same folder as you, and the call returns its report when \
             it has finished, which can take minutes. To have several at work at once, make \
             the calls together.\n",
        ));
    }
    Some(brief.trim_end().to_owned())
}

/// What `event`, reported by the agent that is the outside worker `worker`, is to the session
/// that worker belongs to: the same thing from a sub-agent of that name. `None` for what only
/// concerns the agent's own process, such as its turn beginning and ending, which whoever runs
/// it deals with.
pub fn seen_as(worker: &str, event: AgentEvent) -> Option<AgentEvent> {
    // Everything it names is its own, and must not be taken for the architect's or another
    // worker's of the same name.
    let own = |id: &str| format!("{worker}:{id}");
    let under =
        |parent: Option<String>| Some(parent.map_or_else(|| worker.to_owned(), |p| own(&p)));
    Some(match event {
        AgentEvent::TextDelta {
            item,
            kind,
            text,
            parent,
        } => AgentEvent::TextDelta {
            item: own(&item),
            kind,
            text,
            parent: under(parent),
        },
        AgentEvent::Text {
            item,
            kind,
            text,
            parent,
        } => AgentEvent::Text {
            item: own(&item),
            kind,
            text,
            parent: under(parent),
        },
        AgentEvent::ToolCall {
            id,
            name,
            summary,
            input,
            parent,
        } => AgentEvent::ToolCall {
            id: own(&id),
            name,
            summary,
            input,
            parent: under(parent),
        },
        AgentEvent::ToolResult {
            id,
            output,
            is_error,
        } => AgentEvent::ToolResult {
            id: own(&id),
            output,
            is_error,
        },
        AgentEvent::PermissionRequest(request) => {
            AgentEvent::PermissionRequest(PermissionRequest {
                id: own(&request.id),
                tool_call_id: request.tool_call_id.as_deref().map(own),
                ..request
            })
        }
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
        AgentEvent::SubagentStarted {
            id,
            parent,
            role,
            title,
            task,
            model,
        } => AgentEvent::SubagentStarted {
            id: own(&id),
            parent: under(parent),
            role,
            title,
            task,
            model,
        },
        AgentEvent::SubagentProgress {
            id,
            activity,
            model,
            tokens,
            tool_uses,
        } => AgentEvent::SubagentProgress {
            id: own(&id),
            activity,
            model,
            tokens,
            tool_uses,
        },
        AgentEvent::SubagentFinished { id, outcome } => AgentEvent::SubagentFinished {
            id: own(&id),
            outcome,
        },
        AgentEvent::SubagentSession { id, session } => AgentEvent::SubagentSession {
            id: own(&id),
            session,
        },
        AgentEvent::SubagentUsed {
            id,
            input,
            cache_read,
            output,
            cost_usd,
        } => AgentEvent::SubagentUsed {
            id: own(&id),
            input,
            cache_read,
            output,
            cost_usd,
        },
        // What its turn used is what the worker used. An outside worker's sessions are not
        // kept by its CLI, so this is all that will be known of it.
        AgentEvent::TurnFinished(turn) => AgentEvent::SubagentUsed {
            id: worker.to_owned(),
            input: turn.input_tokens.saturating_sub(turn.cache_read_tokens),
            cache_read: turn.cache_read_tokens.min(turn.input_tokens),
            output: turn.output_tokens,
            cost_usd: turn.session_cost_usd.filter(|cost| *cost > 0.0),
        },
        AgentEvent::Notice { level, text } => AgentEvent::Notice {
            level,
            text: format!("{worker}: {text}"),
        },
        // Its turns, its process, its provider's limits and its headline are not the
        // session's: the session has one architect, and it is not this agent.
        AgentEvent::Activity(None)
        | AgentEvent::Background(_)
        | AgentEvent::Wakeup(_)
        | AgentEvent::TurnStarted
        | AgentEvent::Exited { .. }
        | AgentEvent::RateLimit(_)
        | AgentEvent::Headline { .. } => return None,
    })
}

/// The session the outside worker `worker` runs in with its own provider, where `event` is
/// its agent saying so. What it used is read from that provider's log of the session.
pub fn session_of(worker: &str, event: &AgentEvent) -> Option<AgentEvent> {
    match event {
        AgentEvent::SessionStarted(info) if !info.session_id.is_empty() => {
            Some(AgentEvent::SubagentSession {
                id: worker.to_owned(),
                session: info.session_id.clone(),
            })
        }
        _ => None,
    }
}

/// The request `id` as the worker's own agent knows it, from how the session knows it.
pub fn own_id<'a>(worker: &str, id: &'a str) -> &'a str {
    id.strip_prefix(worker)
        .and_then(|rest| rest.strip_prefix(':'))
        .unwrap_or(id)
}

/// What a sub-agent of a CLI that lets sub-agents start none of their own is told about
/// bringing in a helper through the application instead.
pub fn for_a_sub_agent() -> String {
    format!(
        "Help of your own. Most tasks need none. When a piece of your task is large, stands by \
         itself and can be spelled out, you may hand it to a helper: call the {TOOL} tool of the \
         arbor tools (look it up by that name if it is not among your tools yet) with \
         `provider` (your own, `claude`, or another), with `model` unless its usual one will \
         do, with a name for it in `worker`, and with a brief in `task` that is complete in \
         itself. To have helpers work side by side, make the calls together: up to \
         {UNDER_A_WORKER} at once. A helper brings in none of its own."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{SubagentOutcome, TextKind};

    #[test]
    fn an_architect_with_no_team_is_told_what_help_there_is_and_to_spend_less() {
        let model = |id: &str, note: Option<&str>, default: bool| ModelChoice {
            id: id.into(),
            label: id.into(),
            note: note.map(str::to_owned),
            default,
            delegates: true,
            resolved: None,
            efforts: Vec::new(),
            default_effort: None,
            fast: false,
        };
        // Nothing cheaper and nothing else: nothing to say.
        assert_eq!(on_your_own(Some("big"), &[], &[], true, true), None);

        let own = [model("small", Some("Fast, for simple tasks."), false)];
        let others = [Offered {
            id: "codex".into(),
            label: "Codex".into(),
            models: vec![model("gpt-big", None, true)],
        }];
        let told = on_your_own(Some("big"), &own, &others, true, false).unwrap();
        assert!(told.starts_with("Help you can bring in."), "{told}");
        assert!(
            told.contains("to spend less of their subscriptions"),
            "{told}"
        );
        // It is told when a helper is not worth it, as well as when it is.
        assert!(told.contains("a helper is not free"), "{told}");
        assert!(
            told.contains("Most small requests need no helper at all"),
            "{told}"
        );
        assert!(told.contains("Hand a piece on when it is large"), "{told}");
        assert!(
            told.contains("- A local model, which costs nothing"),
            "{told}"
        );
        assert!(
            told.contains("a cheaper model than yours (`big`)"),
            "{told}"
        );
        assert!(
            told.contains("  - `small`: Fast, for simple tasks.\n"),
            "{told}"
        );
        assert!(told.contains("- A worker on Codex (`codex`)"), "{told}");
        assert!(told.contains("  - `gpt-big`. Its usual one.\n"), "{told}");
        assert!(
            told.contains("call the hand_to_worker tool of the arbor tools"),
            "{told}"
        );

        // A CLI whose helpers run on what it runs on is not read out models of its own, and
        // with no other provider there is no tool to tell of.
        let told = on_your_own(None, &[], &others, false, false).unwrap();
        assert!(
            !told.contains("local model") && !told.contains("cheaper model than"),
            "{told}"
        );
        let told = on_your_own(None, &own, &[], false, false).unwrap();
        assert!(
            told.contains("a cheaper model than yours,") && !told.contains("hand_to_worker"),
            "{told}"
        );
        // Nothing is said of laying the work out to one that may not.
        assert!(
            !told.contains(LAY_OUT) && !told.contains("Look first"),
            "{told}"
        );

        // One that may is told to look only far enough to judge the size of the work, that
        // finishing alone is the usual choice, and when and how to lay the rest out.
        let told = on_your_own(None, &own, &[], false, true).unwrap();
        let order = [
            "Look first, and only enough to judge the size of the work",
            "Finish it yourself, which is the usual choice.",
            "Do it yourself when it is small",
            "Hand a piece on when it is large",
            "Lay the rest out only when the work is large and a wrong result would be costly.",
            "call the lay_out_work tool of the arbor tools",
            "Lay out only what is left to do",
            "Put cheaper models than yours on the workers.",
            "What there is, cheapest first:",
        ];
        let mut from = 0;
        for part in order {
            let at = told[from..]
                .find(part)
                .unwrap_or_else(|| panic!("{part}: {told}"));
            from += at;
        }
    }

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
        assert_eq!(
            (id.as_str(), parent.as_deref()),
            ("outside-1:t1", Some("outside-1"))
        );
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
        let Some(AgentEvent::SubagentStarted { id, parent, .. }) =
            seen(AgentEvent::SubagentStarted {
                id: "s1".into(),
                parent: None,
                role: None,
                title: "Look".into(),
                task: None,
                model: None,
            })
        else {
            panic!("a sub-agent stays one");
        };
        assert_eq!(
            (id.as_str(), parent.as_deref()),
            ("outside-1:s1", Some("outside-1"))
        );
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
