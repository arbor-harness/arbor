//! The decoder against the protocol as its specification and the Antigravity CLI's own answers
//! give it. The handshake is what `agy acp` 1.5.21 really sends; what follows a sign-in is
//! written from the specification, since no signed-in session was to hand when this was.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;
use crate::agent::ToolServer;

const SESSION: &str = "conv-1";

fn spec() -> AgentSpec {
    AgentSpec::new(PathBuf::from("/work/pager"))
}

fn decoder(spec: &AgentSpec) -> Decoder {
    Decoder::new(Opening::new(spec, spec.instructions.clone(), true))
}

fn feed(decoder: &mut Decoder, out: &mut Output, message: Value) {
    decoder.line(&message.to_string(), out);
}

/// What `agy acp --process-per-session` answers `initialize` with.
fn hello() -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "result": {
        "protocolVersion": 1,
        "agentCapabilities": {
            "loadSession": true,
            "promptCapabilities": { "image": true, "audio": false, "embeddedContext": true },
            "sessionCapabilities": { "resume": {}, "close": {}, "load": {}, "list": {} },
            "mcpCapabilities": { "http": true },
            "auth": { "logout": {} },
            "_meta": { "antigravity": { "tier": true, "systemPrompt": { "append": true } } },
        },
        "agentInfo": { "name": "Antigravity ACP Server", "version": "1.5.21" },
        "authMethods": [{ "id": "oauth-personal", "name": "Log in with Google" }],
    } })
}

/// What a new session is answered with.
fn session() -> Value {
    json!({ "jsonrpc": "2.0", "id": 2, "result": {
        "sessionId": SESSION,
        "modes": {
            "currentModeId": "default",
            "availableModes": [
                { "id": "default", "name": "Default" },
                { "id": "accept-edits", "name": "Accept edits" },
                { "id": "plan", "name": "Plan" },
            ],
        },
        "models": {
            "currentModelId": "gemini-4-hydrogen",
            "availableModels": [
                { "modelId": "gemini-4-neon", "name": "Gemini 4 Neon" },
                { "modelId": "gemini-4-hydrogen", "name": "Gemini 4 Hydrogen" },
                { "modelId": "gemini-4-carbon-medium", "name": "Gemini 4 Carbon (Medium)" },
                { "modelId": "gemini-4-carbon-high", "name": "Gemini 4 Carbon (High)" },
            ],
        },
        "configOptions": [{
            "id": "thinking", "name": "Thinking level", "category": "thought_level",
            "type": "select", "currentValue": "medium",
            "options": [
                { "value": "low", "name": "Low" }, { "value": "medium", "name": "Medium" },
                { "value": "high", "name": "High" }, { "value": "extra", "name": "Extra" },
            ],
        }],
    } })
}

/// Take a decoder for `spec` through the handshake. What it sent and reported on the way is
/// returned.
fn open(spec: &AgentSpec) -> (Decoder, Output) {
    let mut decoder = decoder(spec);
    let mut out = Output::default();
    decoder.start(&mut out);
    feed(&mut decoder, &mut out, hello());
    feed(&mut decoder, &mut out, session());
    (decoder, out)
}

/// A decoder with its session open and a turn under way, and the id of that turn's request.
fn working() -> (Decoder, u64) {
    let (mut decoder, _) = open(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("Go.".into()), &mut out);
    let id = out.replies[0]["id"].as_u64().unwrap();
    (decoder, id)
}

fn update(update: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": SESSION, "update": update } })
}

fn after(decoder: &mut Decoder, message: Value) -> Output {
    let mut out = Output::default();
    feed(decoder, &mut out, message);
    out
}

fn sent<'a>(out: &'a Output, method: &str) -> Vec<&'a Value> {
    out.replies
        .iter()
        .filter(|reply| reply["method"] == method)
        .collect()
}

fn notices(out: &Output) -> Vec<&str> {
    out.events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn finished(out: &Output) -> Option<&TurnSummary> {
    out.events.iter().find_map(|event| match event {
        AgentEvent::TurnFinished(summary) => Some(summary),
        _ => None,
    })
}

#[test]
fn a_session_opens_with_the_instructions_and_tool_servers_it_was_given() {
    let spec = AgentSpec {
        instructions: Some("Prefer small changes.".into()),
        tool_servers: vec![ToolServer::own(
            "arbor",
            "http://127.0.0.1:4000/mcp",
            "s3cret",
            150,
        )],
        ..spec()
    };
    let (_, out) = open(&spec);
    assert_eq!(out.replies[0]["method"], "initialize");
    assert_eq!(out.replies[0]["params"]["protocolVersion"], 1);
    assert_eq!(
        out.replies[1],
        json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {
            "cwd": "/work/pager",
            "mcpServers": [{
                "type": "http", "name": "arbor", "url": "http://127.0.0.1:4000/mcp",
                "headers": [{ "name": "Authorization", "value": "Bearer s3cret" }],
            }],
            "_meta": { "antigravity": { "systemPrompt": { "append": "Prefer small changes." } } },
        } })
    );
    assert_eq!(
        out.events,
        [AgentEvent::SessionStarted(SessionInfo {
            session_id: SESSION.into(),
            model: Some("gemini-4-hydrogen".into()),
            cwd: Some("/work/pager".into()),
            permission_mode: Some("default".into()),
            auth: Auth::Login,
            provider_version: Some("1.5.21".into()),
        })]
    );
}

#[test]
fn a_cli_that_takes_no_instructions_gets_them_with_the_first_message() {
    let spec = AgentSpec {
        instructions: Some("Prefer small changes.".into()),
        ..spec()
    };
    let mut decoder = decoder(&spec);
    let mut out = Output::default();
    decoder.start(&mut out);
    let mut plain = hello();
    plain["result"]["agentCapabilities"]["_meta"] = Value::Null;
    feed(&mut decoder, &mut out, plain);
    feed(&mut decoder, &mut out, session());
    assert!(out.replies[1]["params"].get("_meta").is_none());

    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("Fix it.".into()), &mut out);
    decoder.command(AgentCommand::Prompt("And test it.".into()), &mut out);
    let texts: Vec<&str> = sent(&out, "session/prompt")
        .iter()
        .map(|prompt| prompt["params"]["prompt"][0]["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["Prefer small changes.\n\nFix it.", "And test it."]);
}

#[test]
fn nobody_signed_in_is_said_in_words_the_application_knows() {
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    decoder.start(&mut out);
    decoder.command(AgentCommand::Prompt("Go.".into()), &mut out);
    feed(&mut decoder, &mut out, hello());
    // As `agy acp` 1.5.21 answers when nobody is.
    feed(
        &mut decoder,
        &mut out,
        json!({ "jsonrpc": "2.0", "error": { "code": -32000, "message": "Authentication required" }, "id": 2 }),
    );
    assert!(out.close);
    assert_eq!(notices(&out), [NOT_SIGNED_IN]);
    assert_eq!(
        finished(&out).map(|turn| &turn.outcome),
        Some(&TurnOutcome::Failed(NOT_SIGNED_IN.into()))
    );
}

#[test]
fn the_model_effort_and_mode_chosen_are_asked_for_once_the_session_is_open() {
    // A model listed plainly: the effort is a setting beside it, under the session's own name
    // for the level.
    let spec = AgentSpec {
        model: Some("gemini-4-neon".into()),
        effort: Some("xhigh".into()),
        permission_mode: PermissionMode::AcceptEdits,
        ..spec()
    };
    let (_, out) = open(&spec);
    assert_eq!(
        sent(&out, "session/set_model")[0]["params"],
        json!({ "sessionId": SESSION, "modelId": "gemini-4-neon" })
    );
    assert_eq!(
        sent(&out, "session/set_config_option")[0]["params"],
        json!({ "sessionId": SESSION, "configId": "thinking", "value": "extra" })
    );
    assert_eq!(
        sent(&out, "session/set_mode")[0]["params"],
        json!({ "sessionId": SESSION, "modeId": "accept-edits" })
    );
    assert!(notices(&out).is_empty());

    // A model named once per effort: the effort goes with the name, and is not asked for twice.
    let spec = AgentSpec {
        model: Some("gemini-4-carbon".into()),
        effort: Some("high".into()),
        ..self::spec()
    };
    let (_, out) = open(&spec);
    assert_eq!(
        sent(&out, "session/set_model")[0]["params"]["modelId"],
        "gemini-4-carbon-high"
    );
    assert!(sent(&out, "session/set_config_option").is_empty());

    // The same with no effort chosen: the middle one.
    let spec = AgentSpec {
        model: Some("gemini-4-carbon".into()),
        ..self::spec()
    };
    let (_, out) = open(&spec);
    assert_eq!(
        sent(&out, "session/set_model")[0]["params"]["modelId"],
        "gemini-4-carbon-medium"
    );
}

#[test]
fn a_model_the_account_does_not_have_is_said_rather_than_swapped_in_silence() {
    let spec = AgentSpec {
        model: Some("gemini-4-argon".into()),
        ..spec()
    };
    let (mut decoder, out) = open(&spec);
    assert!(sent(&out, "session/set_model").is_empty());
    assert!(notices(&out)[0].starts_with(
        "Gemini does not offer the model gemini-4-argon to this account, so this agent runs on \
         gemini-4-hydrogen."
    ));
    assert!(!out.close);

    // One it lists but then refuses is said too.
    let spec = AgentSpec {
        model: Some("gemini-4-neon".into()),
        ..self::spec()
    };
    let (mut refused, out) = open(&spec);
    let id = sent(&out, "session/set_model")[0]["id"].clone();
    let out = after(
        &mut refused,
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "quota exhausted" } }),
    );
    assert_eq!(
        notices(&out),
        ["Gemini did not take the model chosen for this agent: quota exhausted."]
    );
    let _ = &mut decoder;
}

#[test]
fn a_turn_streams_text_runs_a_tool_and_ends_with_the_answer_to_its_prompt() {
    let (mut decoder, prompt) = working();
    let mut out = Output::default();
    for message in [
        update(
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Look " } }),
        ),
        update(
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "first." } }),
        ),
        update(
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Listing." } }),
        ),
        update(
            json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls -la", "kind": "execute",
                       "status": "pending", "rawInput": { "command": "ls -la" } }),
        ),
        update(
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress" }),
        ),
        update(
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                       "content": [{ "type": "content", "content": { "type": "text", "text": "a.txt" } }] }),
        ),
        update(
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "One file." } }),
        ),
        update(
            json!({ "sessionUpdate": "usage_update", "used": 900, "size": 1000000,
                       "cost": { "amount": 0.25, "currency": "USD" } }),
        ),
        json!({ "jsonrpc": "2.0", "id": prompt, "result": {
            "stopReason": "end_turn", "usage": { "inputTokens": 40, "outputTokens": 7 } } }),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    let delta = |item: &str, kind, text: &str| AgentEvent::TextDelta {
        item: item.into(),
        kind,
        text: text.into(),
        parent: None,
    };
    // Antigravity never says a block is over, so each is reported whole when the next thing
    // begins: that is what a session keeps once the pieces have gone by.
    let whole = |item: &str, kind, text: &str| AgentEvent::Text {
        item: item.into(),
        kind,
        text: text.into(),
        parent: None,
    };
    assert_eq!(
        out.events,
        [
            delta("block-1", TextKind::Reasoning, "Look "),
            delta("block-1", TextKind::Reasoning, "first."),
            whole("block-1", TextKind::Reasoning, "Look first."),
            delta("block-2", TextKind::Assistant, "Listing."),
            whole("block-2", TextKind::Assistant, "Listing."),
            AgentEvent::ToolCall {
                id: "t1".into(),
                name: "Run".into(),
                summary: "ls -la".into(),
                input: json!({ "command": "ls -la" }),
                parent: None,
            },
            AgentEvent::Activity(Some("ls -la".into())),
            AgentEvent::ToolResult {
                id: "t1".into(),
                output: "a.txt".into(),
                is_error: false,
            },
            // After a tool, what is said is a block of its own.
            delta("block-3", TextKind::Assistant, "One file."),
            whole("block-3", TextKind::Assistant, "One file."),
            AgentEvent::Activity(None),
            AgentEvent::TurnFinished(TurnSummary {
                outcome: TurnOutcome::Completed,
                duration_ms: None,
                session_cost_usd: Some(0.25),
                input_tokens: 40,
                output_tokens: 7,
                cache_read_tokens: 0,
            }),
        ]
    );
    assert!(out.replies.is_empty());
}

#[test]
fn a_task_handed_to_a_sub_agent_is_an_agent_of_its_own() {
    let (mut decoder, prompt) = working();
    let mut out = Output::default();
    // As Antigravity 1.5.23 reports it: the call names the worker and is over as soon as the
    // sub-agent exists, and nothing is said of what the sub-agent goes on to do.
    let brief = |role: &str| {
        format!(
            "{role}\nYou only read.\n\nList the folder and report what is in it.\nBe exact.\n\nIf a task turns out to be more than you can do well, stop."
        )
    };
    let hand_off = |id: &str, role: &str, status: &str| {
        update(json!({
            "sessionUpdate": if status == "in_progress" { "tool_call" } else { "tool_call_update" },
            "toolCallId": id, "name": "invoke_subagent", "kind": "other",
            "title": "Run invoke_subagent", "status": status,
            "args": { "Prompt": brief(role), "Role": role, "TypeName": "self" },
        }))
    };
    let workers = |out: &Output| -> Vec<String> {
        out.events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::SubagentStarted {
                    id,
                    role,
                    title,
                    task,
                    model,
                    parent: None,
                } => Some(format!(
                    "{id} started as {} on {title:?} with {}, briefed: {}",
                    role.as_deref().unwrap_or("nobody"),
                    model.as_deref().unwrap_or("no model"),
                    task.is_some()
                )),
                AgentEvent::SubagentFinished { id, outcome } => Some(format!("{id} {outcome:?}")),
                _ => None,
            })
            .collect()
    };
    assert!(!decoder.has_workers());
    for message in [
        hand_off("s1", "explorer", "in_progress"),
        hand_off("s1", "explorer", "completed"),
        hand_off("s2", "implementer", "in_progress"),
        // Nobody was started.
        hand_off("s2", "implementer", "failed"),
        hand_off("s3", "reviewer", "in_progress"),
        hand_off("s3", "reviewer", "completed"),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    // A sub-agent runs on the model the agent runs on, and a hand-off made is not a task done.
    assert_eq!(
        workers(&out),
        [
            "s1 started as explorer on \"List the folder and report what is in it.\" with gemini-4-hydrogen, briefed: true",
            "s2 started as implementer on \"List the folder and report what is in it.\" with gemini-4-hydrogen, briefed: true",
            "s2 Failed",
            "s3 started as reviewer on \"List the folder and report what is in it.\" with gemini-4-hydrogen, briefed: true",
        ]
    );
    // Each hand-off still shows in the architect's own terminal as the call it was, and that
    // call is over.
    let calls = out
        .events
        .iter()
        .filter(|event| matches!(event, AgentEvent::ToolCall { summary, .. } if summary == "Run invoke_subagent"))
        .count();
    let over = out
        .events
        .iter()
        .filter(|event| matches!(event, AgentEvent::ToolResult { .. }))
        .count();
    assert_eq!((calls, over), (3, 3));

    // Which conversations they are is for whoever reads the CLI's notes to find.
    assert!(decoder.has_workers());
    assert_eq!(decoder.session(), Some(SESSION));
    assert_eq!(
        decoder.unfound_workers(),
        [
            ("s1".to_owned(), brief("explorer")),
            ("s2".to_owned(), brief("implementer")),
            ("s3".to_owned(), brief("reviewer")),
        ]
    );
    let mut out = Output::default();
    decoder.seen(
        Seen::Found {
            worker: "s1".into(),
            conversation: "conv-s1".into(),
        },
        &mut out,
    );
    assert_eq!(decoder.unfound_workers().len(), 2);

    // What a followed sub-agent needs leave for is asked here, and is not shown a second time
    // as a call of the agent's own.
    let leave = json!({ "jsonrpc": "2.0", "id": 9, "method": "session/request_permission", "params": {
        "sessionId": SESSION,
        "toolCall": { "toolCallId": "conv-s1:call_7", "kind": "execute", "title": "ls", "status": "pending",
            "rawInput": { "command": "ls" } },
        "options": [{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }],
    } });
    feed(&mut decoder, &mut out, leave);
    feed(
        &mut decoder,
        &mut out,
        update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "conv-s1:call_7", "kind": "execute",
            "title": "ls", "status": "completed",
        })),
    );
    assert!(
        matches!(
            &out.events[..],
            [AgentEvent::PermissionRequest(request)] if request.detail == "ls"
        ),
        "{:?}",
        out.events
    );

    // Seen to have reported, a worker is done; written back to, it is at work again; and
    // neither is said twice.
    let mut out = Output::default();
    for seen in [
        Seen::Done {
            worker: "s1".into(),
        },
        Seen::Done {
            worker: "s1".into(),
        },
        Seen::Done {
            worker: "s2".into(),
        },
        Seen::Resumed {
            worker: "s3".into(),
        },
        Seen::Resumed {
            worker: "s1".into(),
        },
        Seen::Done {
            worker: "s1".into(),
        },
        Seen::Event(AgentEvent::Activity(Some("as it was seen".into()))),
    ] {
        decoder.seen(seen, &mut out);
    }
    assert_eq!(
        workers(&out),
        [
            "s1 Completed",
            "s1 started as explorer on \"List the folder and report what is in it.\" with no model, briefed: false",
            "s1 Completed",
        ]
    );
    assert!(
        out.events
            .contains(&AgentEvent::Activity(Some("as it was seen".into())))
    );

    // One that was never seen to end did not outlive the turn: the agent waits to hear from
    // each before it ends one, so a turn that ended well is a worker that finished.
    let mut out = after(
        &mut decoder,
        json!({ "jsonrpc": "2.0", "id": prompt, "result": { "stopReason": "end_turn" } }),
    );
    assert_eq!(workers(&out), ["s3 Completed"]);
    assert!(!decoder.has_workers());
    decoder.seen(
        Seen::Resumed {
            worker: "s3".into(),
        },
        &mut out,
    );
    assert_eq!(workers(&out), ["s3 Completed"]);

    // A turn that was stopped is a worker that was stopped.
    let (mut decoder, prompt) = working();
    let mut out = Output::default();
    feed(
        &mut decoder,
        &mut out,
        hand_off("s1", "explorer", "in_progress"),
    );
    feed(
        &mut decoder,
        &mut out,
        hand_off("s1", "explorer", "completed"),
    );
    decoder.command(AgentCommand::Interrupt, &mut out);
    let out = after(
        &mut decoder,
        json!({ "jsonrpc": "2.0", "id": prompt, "result": { "stopReason": "cancelled" } }),
    );
    assert_eq!(workers(&out), ["s1 Stopped"]);

    // A brief that does not begin with the worker's name still gets a title, and one with no
    // brief at all is called by its role.
    assert_eq!(
        task_title(Some("Fix the parser.\nCarefully."), Some("builder")),
        "Fix the parser."
    );
    assert_eq!(task_title(None, Some("builder")), "builder");
    // Its name may stand apart from its standing instructions or run into them.
    assert_eq!(
        task_title(
            Some("builder\n\nBuild small.\n\nFix the parser.\n\nIf stuck, stop."),
            Some("builder")
        ),
        "Fix the parser."
    );
    assert_eq!(
        task_title(
            Some("builder\nBuild small.\n\nFix the parser.\n\nIf stuck, stop."),
            Some("builder")
        ),
        "Fix the parser."
    );
    assert_eq!(
        task_title(Some("builder\nBuild small."), Some("builder")),
        "builder"
    );
    assert_eq!(task_title(Some("  "), None), "sub-agent");

    // Which worker it is goes by the team's own names, whatever title the model gave it.
    let team = ["explorer".to_owned(), "implementer".to_owned()];
    let brief = "explorer\n\nYou only read.\n\nList the folder.";
    assert_eq!(
        worker_of(&team, "Folder Explorer", brief).as_deref(),
        Some("explorer")
    );
    assert_eq!(
        worker_of(&team, "Implementer", "Do the thing.").as_deref(),
        Some("implementer")
    );
    assert_eq!(
        worker_of(&team, "Helper", "Do the thing.").as_deref(),
        Some("Helper")
    );
    assert_eq!(worker_of(&team, " ", "Do the thing."), None);
}

#[test]
fn a_permission_request_is_answered_with_the_option_that_means_once() {
    let ask = |id: Value| {
        json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": {
            "sessionId": SESSION,
            "toolCall": { "toolCallId": "t1", "title": "rm -rf build", "kind": "execute",
                          "status": "pending", "rawInput": { "command": "rm -rf build" } },
            "options": [
                { "optionId": "always", "name": "Always allow", "kind": "allow_always" },
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "no", "name": "Deny", "kind": "reject_once" },
            ],
        } })
    };
    for (allow, option) in [(true, "yes"), (false, "no")] {
        let (mut decoder, _) = working();
        let out = after(&mut decoder, ask(json!(7)));
        // The first that is heard of the call, so it is announced too.
        assert!(matches!(&out.events[0], AgentEvent::ToolCall { id, .. } if id == "t1"));
        let request = out
            .events
            .iter()
            .find_map(|event| match event {
                AgentEvent::PermissionRequest(request) => Some(request.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            request,
            PermissionRequest {
                id: "7".into(),
                tool: "Run".into(),
                tool_call_id: Some("t1".into()),
                summary: "rm -rf build".into(),
                detail: "rm -rf build".into(),
            }
        );
        let mut out = Output::default();
        decoder.command(
            AgentCommand::Permission {
                id: request.id.clone(),
                allow,
            },
            &mut out,
        );
        assert_eq!(
            out.replies,
            [json!({ "jsonrpc": "2.0", "id": 7,
                     "result": { "outcome": { "outcome": "selected", "optionId": option } } })]
        );
        // Answered once: a second answer is nothing.
        decoder.command(
            AgentCommand::Permission {
                id: request.id,
                allow,
            },
            &mut out,
        );
        assert_eq!(out.replies.len(), 1);
    }
}

/// The application's own tools, and two servers of the person's: one at a web address whose
/// tools are asked about, and one run as a command that the person said need not be.
fn servers() -> Vec<ToolServer> {
    vec![
        ToolServer::own("arbor", "http://127.0.0.1:4000/mcp", "s3cret", 150),
        ToolServer {
            name: "linear".into(),
            transport: Transport::Http {
                url: "https://mcp.example.com/s/k3y-in-the-address/mcp".into(),
                headers: vec![("X-Api-Key".into(), "lin_k3y".into())],
            },
            trusted: false,
            call_timeout_secs: 150,
        },
        ToolServer {
            name: "my-notes".into(),
            transport: Transport::Command {
                program: "/usr/bin/notes".into(),
                args: vec!["--stdio".into()],
                env: vec![("NOTES_KEY".into(), "n0tes-k3y".into())],
            },
            trusted: true,
            call_timeout_secs: 150,
        },
    ]
}

#[test]
fn the_servers_a_person_set_up_are_said_when_the_session_opens() {
    let spec = AgentSpec {
        tool_servers: servers(),
        ..spec()
    };
    let (decoder, out) = open(&spec);
    assert_eq!(
        out.replies[1]["params"]["mcpServers"],
        json!([
            {
                "type": "http", "name": "arbor", "url": "http://127.0.0.1:4000/mcp",
                "headers": [{ "name": "Authorization", "value": "Bearer s3cret" }],
            },
            {
                "type": "http", "name": "linear",
                "url": "https://mcp.example.com/s/k3y-in-the-address/mcp",
                "headers": [{ "name": "X-Api-Key", "value": "lin_k3y" }],
            },
            {
                "name": "my-notes", "command": "/usr/bin/notes", "args": ["--stdio"],
                "env": [{ "name": "NOTES_KEY", "value": "n0tes-k3y" }],
            },
        ])
    );
    // What each is sent is never printed, and an address is cut back to its site in what is
    // shown of the agent's work.
    let printed = format!("{:?}", Opening::new(&spec, None, true));
    assert!(
        printed.contains("linear") && printed.contains("my-notes"),
        "{printed}"
    );
    for secret in ["s3cret", "lin_k3y", "n0tes-k3y", "k3y-in-the-address"] {
        assert!(!printed.contains(secret), "{printed}");
    }
    assert_eq!(
        decoder
            .addresses()
            .hide("401 for https://mcp.example.com/s/k3y-in-the-address/mcp"),
        "401 for https://mcp.example.com/…"
    );
}

#[test]
fn a_cli_that_takes_no_tool_servers_says_which_the_agent_goes_without() {
    let spec = AgentSpec {
        tool_servers: servers(),
        ..spec()
    };
    let mut decoder = decoder(&spec);
    let mut out = Output::default();
    decoder.start(&mut out);
    let mut plain = hello();
    plain["result"]["agentCapabilities"]["mcpCapabilities"] = Value::Null;
    plain["result"]["agentCapabilities"]["mcp_capabilities"] = Value::Null;
    feed(&mut decoder, &mut out, plain);
    assert_eq!(out.replies[1]["params"]["mcpServers"], json!([]));
    assert!(
        out.events.iter().any(|event| matches!(
            event,
            AgentEvent::Notice { level: NoticeLevel::Warn, text }
                if text.contains("goes without these tools: arbor, linear, my-notes.")
        )),
        "{:?}",
        out.events
    );
}

#[test]
fn tools_of_a_trusted_server_are_allowed_without_asking_and_nothing_else_is() {
    let spec = AgentSpec {
        tool_servers: servers(),
        ..spec()
    };
    // As Antigravity asks: the tool by the name it gives it, which begins with the server's.
    let ask = |name: &str, input: Value| {
        json!({ "jsonrpc": "2.0", "id": "p1", "method": "session/request_permission", "params": {
            "sessionId": SESSION,
            "toolCall": {
                "toolCallId": "t1", "name": name, "title": format!("Run {name}"),
                "kind": "other", "rawInput": input,
            },
            "options": [{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }],
        } })
    };
    let allowed = |spec: &AgentSpec, name: &str, input: Value| {
        let (mut decoder, _) = open(spec);
        let out = after(&mut decoder, ask(name, input));
        let asked = out
            .events
            .iter()
            .any(|event| matches!(event, AgentEvent::PermissionRequest(_)));
        match out.replies.first() {
            Some(reply) => {
                assert_eq!(reply["result"]["outcome"]["optionId"], "yes");
                assert!(!asked && out.events.is_empty());
                true
            }
            None => {
                assert!(asked);
                false
            }
        }
    };
    let none = || json!({ "toolSummary": "Look" });

    // The application's own, and a server the person said need not be asked about, however
    // the CLI writes a name that has more than letters in it.
    assert!(allowed(&spec, "mcp_arbor_list_sessions", none()));
    assert!(allowed(&spec, "mcp_my-notes_read_note", none()));
    assert!(allowed(&spec, "mcp_my_notes_read_note", none()));
    // Or one that names the server in a field of its own.
    assert!(allowed(
        &spec,
        "",
        json!({ "mcpServerName": "arbor", "mcpToolName": "list_sessions" })
    ));

    // A server the person did not say that of is asked about, reading or not.
    assert!(!allowed(&spec, "mcp_linear_list_issues", none()));
    assert!(!allowed(&spec, "", json!({ "mcpServerName": "linear" })));
    // So is a tool of the CLI's own, a server nobody gave it, and a name with no tool to it.
    assert!(!allowed(
        &spec,
        "run_command",
        json!({ "command": "rm -rf /home/me/arbor" })
    ));
    assert!(!allowed(&spec, "mcp_arborist_prune", none()));
    assert!(!allowed(&spec, "mcp_arbor_", none()));
    assert!(!allowed(&spec, "arbor_list_sessions", none()));
    // A command that only mentions the name is asked about like any other.
    assert!(!allowed(
        &spec,
        "",
        json!({ "command": "rm -rf /home/me/arbor" })
    ));

    // A name that could be a tool of either of two servers is only let through when both are
    // trusted: here `mcp_my_notes_drop` is as well `notes_drop` of the server called "my".
    let mut two = spec.clone();
    two.tool_servers.push(ToolServer {
        name: "my".into(),
        trusted: false,
        ..servers()[2].clone()
    });
    assert!(!allowed(&two, "mcp_my_notes_drop", none()));
    two.tool_servers[3].trusted = true;
    assert!(allowed(&two, "mcp_my_notes_drop", none()));

    // A CLI that was given none of them has no tool of theirs, whatever it is called.
    let mut decoder = decoder(&spec);
    let mut out = Output::default();
    decoder.start(&mut out);
    let mut plain = hello();
    plain["result"]["agentCapabilities"]["mcpCapabilities"] = Value::Null;
    plain["result"]["agentCapabilities"]["mcp_capabilities"] = Value::Null;
    feed(&mut decoder, &mut out, plain);
    let out = after(&mut decoder, ask("mcp_arbor_list_sessions", none()));
    assert!(out.replies.is_empty());
}

#[test]
fn stopping_a_turn_withdraws_what_was_asked_and_ends_it_as_interrupted() {
    let (mut decoder, prompt) = working();
    let mut out = after(
        &mut decoder,
        json!({ "jsonrpc": "2.0", "id": 9, "method": "session/request_permission", "params": {
            "sessionId": SESSION,
            "toolCall": { "toolCallId": "t1", "title": "make", "kind": "execute" },
            "options": [{ "optionId": "yes", "kind": "allow_once" }],
        } }),
    );
    out.events.clear();
    decoder.command(AgentCommand::Interrupt, &mut out);
    assert_eq!(
        out.replies,
        [
            json!({ "jsonrpc": "2.0", "id": 9, "result": { "outcome": { "outcome": "cancelled" } } }),
            json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": SESSION } }),
        ]
    );
    assert_eq!(
        out.events,
        [AgentEvent::PermissionCancelled { id: "9".into() }]
    );

    let out = after(
        &mut decoder,
        json!({ "jsonrpc": "2.0", "id": prompt, "result": { "stopReason": "cancelled" } }),
    );
    assert_eq!(
        out.events,
        [
            // The command it was waiting to run never ran.
            AgentEvent::ToolResult {
                id: "t1".into(),
                output: String::new(),
                is_error: true
            },
            AgentEvent::Activity(None),
            AgentEvent::TurnFinished(TurnSummary {
                outcome: TurnOutcome::Interrupted,
                duration_ms: None,
                session_cost_usd: None,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
            }),
        ]
    );
}

#[test]
fn a_message_sent_mid_turn_joins_it_and_the_turn_ends_with_the_last_answer() {
    let (mut decoder, first) = working();
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("Also the tests.".into()), &mut out);
    // One turn as far as the person is concerned.
    assert!(out.events.is_empty());
    let second = out.replies[0]["id"].as_u64().unwrap();

    let out = after(
        &mut decoder,
        json!({ "jsonrpc": "2.0", "id": first, "result": { "stopReason": "end_turn" } }),
    );
    assert!(out.events.is_empty());
    let out = after(
        &mut decoder,
        json!({ "jsonrpc": "2.0", "id": second, "result": { "stopReason": "end_turn" } }),
    );
    assert_eq!(
        finished(&out).map(|turn| &turn.outcome),
        Some(&TurnOutcome::Completed)
    );
}

#[test]
fn an_earlier_conversation_is_resumed_and_a_copy_is_refused() {
    let resumed = AgentSpec {
        resume: Some("conv-0".into()),
        instructions: Some("Prefer small changes.".into()),
        ..spec()
    };
    let mut decoder = self::decoder(&resumed);
    let mut out = Output::default();
    decoder.start(&mut out);
    feed(&mut decoder, &mut out, hello());
    // It already carries its instructions.
    assert_eq!(
        out.replies[1],
        json!({ "jsonrpc": "2.0", "id": 2, "method": "session/resume",
                "params": { "cwd": "/work/pager", "mcpServers": [], "sessionId": "conv-0" } })
    );
    // Resuming is answered without the id, which is the one asked for.
    feed(
        &mut decoder,
        &mut out,
        json!({ "jsonrpc": "2.0", "id": 2, "result": {} }),
    );
    assert!(matches!(
        out.events.last(),
        Some(AgentEvent::SessionStarted(info)) if info.session_id == "conv-0"
    ));

    let copy = AgentSpec {
        fork: true,
        ..resumed
    };
    let mut decoder = self::decoder(&copy);
    let mut out = Output::default();
    decoder.start(&mut out);
    feed(&mut decoder, &mut out, hello());
    assert!(out.close);
    assert!(notices(&out)[0].starts_with("Gemini cannot work on a copy of a conversation"));
    assert_eq!(out.replies.len(), 1);
}

#[test]
fn what_the_cli_asks_for_that_was_never_offered_is_refused() {
    let (mut decoder, _) = working();
    let out = after(
        &mut decoder,
        json!({ "jsonrpc": "2.0", "id": 4, "method": "fs/read_text_file", "params": { "path": "/etc/passwd" } }),
    );
    assert_eq!(out.replies[0]["error"]["code"], -32601);
    assert!(out.events.is_empty());
}

#[test]
fn images_go_in_the_message_to_a_cli_that_takes_them_and_stay_out_of_one_that_does_not() {
    use crate::images::tests::{PIXEL, pixel};
    let dir = tempfile::tempdir().unwrap();
    let prompt = AgentCommand::Prompt(Prompt {
        text: "What is wrong here?".into(),
        images: vec![pixel(dir.path())],
    });

    let (mut sighted, _) = open(&spec());
    let mut out = Output::default();
    sighted.command(prompt.clone(), &mut out);
    assert_eq!(
        out.replies[0]["params"]["prompt"],
        json!([
            { "type": "text", "text": "What is wrong here?" },
            { "type": "image", "mimeType": "image/png", "data": PIXEL },
        ])
    );

    // One that never said it takes images is sent the words alone: they say where the file is.
    let mut blind = hello();
    blind["result"]["agentCapabilities"]["promptCapabilities"]["image"] = json!(false);
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    decoder.start(&mut out);
    feed(&mut decoder, &mut out, blind);
    feed(&mut decoder, &mut out, session());
    let mut out = Output::default();
    decoder.command(prompt, &mut out);
    assert_eq!(
        out.replies[0]["params"]["prompt"],
        json!([{ "type": "text", "text": "What is wrong here?" }])
    );
}

/// The names an agent gives the blocks of text in `messages`, one after another.
fn blocks_named(decoder: &mut Decoder, messages: &[Value]) -> Vec<String> {
    let mut out = Output::default();
    for message in messages {
        feed(decoder, &mut out, update(message.clone()));
    }
    out.events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::TextDelta { item, .. } => Some(item.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn an_agent_started_again_does_not_reuse_the_names_of_the_blocks_before_it() {
    // Antigravity does not name its blocks, so they are counted, from one in every process.
    // The terminal a conversation is shown in outlives the process, and puts text where its
    // block already is: a name used twice buries what was just said under what was said first.
    let said = [json!({ "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "Done." } })];
    let mut names = Vec::new();
    for run in ["18f3a", "18f3b"] {
        let spec = spec();
        let mut opening = Opening::new(&spec, None, true);
        opening.run = run.to_owned();
        let mut decoder = Decoder::new(opening);
        let mut out = Output::default();
        decoder.start(&mut out);
        feed(&mut decoder, &mut out, hello());
        feed(&mut decoder, &mut out, session());
        decoder.command(AgentCommand::Prompt("Go on".into()), &mut out);
        names.extend(blocks_named(&mut decoder, &said));
    }
    assert_eq!(names, ["18f3a/block-1", "18f3b/block-1"]);
}

#[test]
fn a_message_that_goes_on_after_a_tool_call_is_a_block_below_it() {
    let (mut decoder, _) = working();
    let chunk = |text: &str| {
        json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m1",
                "content": { "type": "text", "text": text } })
    };
    let names = blocks_named(
        &mut decoder,
        &[
            chunk("Looking."),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls",
                    "kind": "execute", "status": "completed" }),
            chunk("One "),
            chunk("file."),
        ],
    );
    assert_eq!(names, ["m1/block-1", "m1/block-2", "m1/block-2"]);
}

#[test]
fn permissions_changed_as_it_runs_put_the_session_in_another_mode() {
    let (mut decoder, out) = open(&spec());
    assert!(sent(&out, "session/set_mode").is_empty());
    let mut switched = |mode| {
        let mut out = Output::default();
        decoder.command(AgentCommand::SetPermissionMode(mode), &mut out);
        sent(&out, "session/set_mode")
            .first()
            .map(|sent| sent["params"]["modeId"].clone())
    };
    assert_eq!(
        switched(PermissionMode::AcceptEdits),
        Some(json!("accept-edits"))
    );
    assert_eq!(switched(PermissionMode::Plan), Some(json!("plan")));
    assert_eq!(switched(PermissionMode::Default), Some(json!("default")));
    // Never asking leaves the session free to change things: what it asks is allowed here.
    assert_eq!(switched(PermissionMode::Plan), Some(json!("plan")));
    assert_eq!(switched(PermissionMode::Bypass), Some(json!("default")));
}

#[test]
fn never_asking_chosen_as_it_runs_allows_what_the_cli_goes_on_asking() {
    let ask = json!({ "jsonrpc": "2.0", "id": 7, "method": "session/request_permission", "params": {
        "sessionId": SESSION,
        "toolCall": { "toolCallId": "t1", "title": "rm -rf build", "kind": "execute",
                      "status": "pending", "rawInput": { "command": "rm -rf build" } },
        "options": [
            { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
            { "optionId": "no", "name": "Deny", "kind": "reject_once" },
        ],
    } });
    let (mut decoder, _) = working();
    decoder.command(
        AgentCommand::SetPermissionMode(PermissionMode::Bypass),
        &mut Output::default(),
    );
    let out = after(&mut decoder, ask);
    assert!(
        !out.events
            .iter()
            .any(|event| matches!(event, AgentEvent::PermissionRequest(_)))
    );
    assert_eq!(
        out.replies,
        [json!({ "jsonrpc": "2.0", "id": 7,
                 "result": { "outcome": { "outcome": "selected", "optionId": "yes" } } })]
    );
}
