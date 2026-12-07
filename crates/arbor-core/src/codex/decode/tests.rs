//! The Codex decoder against sessions captured from the real CLI (`tests/fixtures/codex_*`,
//! recorded through this adapter with a stand-in model behind Codex), and against single
//! messages for the cases a capture cannot show.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;
use crate::agent::{Role, ToolServer};
use crate::transcript::{Entry, ToolState};
use crate::tree::{AgentTree, NodeState, ROOT};

const COMMANDS: &str = include_str!("../../../tests/fixtures/codex_commands.ndjson");
const TEAM: &str = include_str!("../../../tests/fixtures/codex_team.ndjson");
const EDIT_DENIED: &str = include_str!("../../../tests/fixtures/codex_edit_denied.ndjson");
const INTERRUPT: &str = include_str!("../../../tests/fixtures/codex_interrupt.ndjson");

const THREAD: &str = "thread-root";
const SUB: &str = "thread-sub";

fn spec() -> AgentSpec {
    AgentSpec::new(PathBuf::from("/work/pager"))
}

fn decoder(spec: &AgentSpec) -> Decoder {
    Decoder::new(Opening::new(spec, None, true))
}

/// A decoder whose conversation is open, as a ChatGPT login would leave it, with what it
/// reported and sent on the way already cleared.
fn opened(spec: &AgentSpec) -> Decoder {
    let mut decoder = decoder(spec);
    let mut out = Output::default();
    open(
        &mut decoder,
        &mut out,
        json!({ "type": "chatgpt", "email": null, "planType": "plus" }),
    );
    decoder
}

/// Take `decoder` through the handshake to an open conversation.
fn open(decoder: &mut Decoder, out: &mut Output, account: Value) {
    decoder.start(out);
    feed(
        decoder,
        out,
        json!({ "id": 1, "result": { "userAgent": "arbor/0.172.0 (Linux) x" } }),
    );
    feed(
        decoder,
        out,
        json!({ "id": 2, "result": { "account": account, "requiresOpenaiAuth": true } }),
    );
    if !out.close {
        feed(
            decoder,
            out,
            json!({ "id": 3, "result": { "thread": { "id": THREAD }, "model": "gpt-big", "cwd": "/work/pager" } }),
        );
    }
}

fn feed(decoder: &mut Decoder, out: &mut Output, message: Value) {
    decoder.line(&message.to_string(), out);
}

/// What `message` makes a freshly opened decoder report and send.
fn after(decoder: &mut Decoder, message: Value) -> Output {
    let mut out = Output::default();
    feed(decoder, &mut out, message);
    out
}

fn told(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

/// Replay a captured session the way it was recorded: one message from the person at the
/// start, and every approval answered with `answer`. `before` sees each line before the
/// decoder does, for commands that were sent part-way through.
fn replay(
    capture: &str,
    spec: &AgentSpec,
    answer: bool,
    mut before: impl FnMut(&Value, &mut Decoder, &mut Output),
) -> Output {
    let mut decoder = decoder(spec);
    let mut out = Output::default();
    decoder.start(&mut out);
    decoder.command(AgentCommand::Prompt("Go.".into()), &mut out);
    let mut answered = 0;
    for line in capture.lines() {
        before(&serde_json::from_str(line).unwrap(), &mut decoder, &mut out);
        decoder.line(line, &mut out);
        let asked: Vec<String> = out.events[answered..]
            .iter()
            .filter_map(|event| match event {
                AgentEvent::PermissionRequest(request) => Some(request.id.clone()),
                _ => None,
            })
            .collect();
        answered = out.events.len();
        for id in asked {
            decoder.command(AgentCommand::Permission { id, allow: answer }, &mut out);
        }
    }
    assert!(!out.close);
    out
}

fn text(item: &str, kind: TextKind, text: &str) -> AgentEvent {
    AgentEvent::Text {
        item: item.into(),
        kind,
        text: text.into(),
        parent: None,
    }
}

fn delta(item: &str, kind: TextKind, text: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        item: item.into(),
        kind,
        text: text.into(),
        parent: None,
    }
}

fn notices(out: &Output) -> Vec<(NoticeLevel, &str)> {
    out.events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Notice { level, text } => Some((*level, text.as_str())),
            _ => None,
        })
        .collect()
}

fn methods(out: &Output) -> Vec<&str> {
    out.replies
        .iter()
        .filter_map(|reply| reply["method"].as_str())
        .collect()
}

// ---------------------------------------------------------------------- captured sessions

#[test]
fn a_captured_session_decodes_to_the_expected_events() {
    let out = replay(COMMANDS, &spec(), true, |_, _, _| {});

    let thread = "01a23405-c544-7310-989e-6fbf1aef5b3b";
    let (listing, writing) = (
        "exec-1cf43047-60cd-4270-ad60-52345a553b5a",
        "exec-21ad044c-d4d8-4650-95ff-8abd607cd4df",
    );
    let shell = |id: &str, command: &str, wrapped: &str| AgentEvent::ToolCall {
        id: id.into(),
        name: "Shell".into(),
        summary: command.into(),
        input: json!({ "command": wrapped, "cwd": "/work/pager" }),
        parent: None,
    };
    let write = "echo hi > note.txt && cat note.txt";
    let expected = [
        // Said as soon as the message is sent, before Codex has answered anything.
        AgentEvent::TurnStarted,
        AgentEvent::SessionStarted(SessionInfo {
            session_id: thread.into(),
            model: Some("gpt-6.2-sol".into()),
            cwd: Some("/work/pager".into()),
            permission_mode: Some("read-only, approvals on-request".into()),
            // The capture ran against a stand-in model, which needs no login.
            auth: Auth::Unknown,
            provider_version: Some("0.172.0".into()),
        }),
        delta("rs_1_0", TextKind::Reasoning, "Look at the folder first."),
        text("rs_1_0", TextKind::Reasoning, "Look at the folder first."),
        shell(listing, "ls", "/bin/bash -lc ls"),
        AgentEvent::Activity(Some("Shell: ls".into())),
        AgentEvent::ToolResult {
            id: listing.into(),
            output: "README.md\npager.py\n".into(),
            is_error: false,
        },
        delta("msg_2_0", TextKind::Assistant, "I can see the pr"),
        delta("msg_2_0", TextKind::Assistant, "oject. I will wr"),
        delta("msg_2_0", TextKind::Assistant, "ite a note next."),
        text(
            "msg_2_0",
            TextKind::Assistant,
            "I can see the project. I will write a note next.",
        ),
        shell(
            writing,
            write,
            "/bin/bash -lc 'echo hi > note.txt && cat note.txt'",
        ),
        AgentEvent::Activity(Some(format!("Shell: {write}"))),
        AgentEvent::PermissionRequest(PermissionRequest {
            id: "0".into(),
            tool: "Shell".into(),
            tool_call_id: Some(writing.into()),
            summary: write.into(),
            detail: format!("{write}\n\nCodex says: Write a note file in the project"),
        }),
        AgentEvent::ToolResult {
            id: writing.into(),
            output: "hi\n".into(),
            is_error: false,
        },
        delta("msg_3_0", TextKind::Assistant, "Done. I wrot"),
        delta("msg_3_0", TextKind::Assistant, "e note.txt."),
        text("msg_3_0", TextKind::Assistant, "Done. I wrote note.txt."),
        AgentEvent::TurnFinished(TurnSummary {
            outcome: TurnOutcome::Completed,
            duration_ms: Some(570),
            session_cost_usd: None,
            input_tokens: 3840,
            output_tokens: 186,
            cache_read_tokens: 3000,
        }),
    ];
    for (at, (got, want)) in out.events.iter().zip(&expected).enumerate() {
        assert_eq!(got, want, "event {at}");
    }
    assert_eq!(out.events.len(), expected.len());

    // What was sent: the handshake, the conversation, the message, and the approval.
    assert_eq!(
        methods(&out),
        [
            "initialize",
            "initialized",
            "account/read",
            "thread/start",
            "turn/start"
        ]
    );
    assert_eq!(
        out.replies[3]["params"],
        json!({ "cwd": "/work/pager", "approvalPolicy": "on-request", "sandbox": "read-only" })
    );
    assert_eq!(
        out.replies[4]["params"],
        json!({ "threadId": thread, "input": [{ "type": "text", "text": "Go." }] })
    );
    assert_eq!(
        out.replies[5],
        json!({ "id": 0, "result": { "decision": "accept" } })
    );
    assert_eq!(out.replies.len(), 6);
}

#[test]
fn a_captured_delegation_reports_the_sub_agents_life() {
    let spec = AgentSpec {
        team: vec![
            Role {
                name: "explorer".into(),
                description: "Finds things.".into(),
                instructions: "You investigate and report.".into(),
                model: Some("gpt-6-luna".into()),
                effort: None,
                runs_on: None,
            },
            Role {
                name: "implementer".into(),
                description: "Makes the change.".into(),
                instructions: String::new(),
                model: None,
                effort: None,
                runs_on: None,
            },
        ],
        ..spec()
    };
    let out = replay(TEAM, &spec, true, |_, _, _| {});
    let sub = "01a23405-f64f-7080-ad2f-294aa935c3ed";

    assert!(out.events.contains(&AgentEvent::SubagentStarted {
        id: sub.into(),
        parent: None,
        // The task was named `explorer_list_files`, as the architect is asked to.
        role: Some("explorer".into()),
        title: "list files".into(),
        task: None,
        model: Some("gpt-6-luna".into()),
    }));
    assert!(out.events.contains(&AgentEvent::SubagentFinished {
        id: sub.into(),
        outcome: SubagentOutcome::Completed,
    }));
    let finished = out
        .events
        .iter()
        .filter(|event| matches!(event, AgentEvent::SubagentFinished { .. }))
        .count();
    assert_eq!(finished, 1, "its turn ending and its report are one ending");

    // Everything is in the right terminal once the events are folded into a tree.
    let mut tree = AgentTree::new("architect", &spec.team);
    for event in &out.events {
        tree.apply(event);
    }
    let children: Vec<(&str, Option<&str>, NodeState)> = tree
        .root()
        .children
        .iter()
        .map(|&id| {
            let node = tree.node(id);
            (node.title.as_str(), node.role.as_deref(), node.state)
        })
        .collect();
    assert_eq!(
        children,
        [
            ("list files", Some("explorer"), NodeState::Done),
            ("implementer", Some("implementer"), NodeState::Planned),
        ]
    );
    let explorer = tree.node(tree.root().children[0]);
    assert_eq!(explorer.model.as_deref(), Some("gpt-6-luna"));
    assert_eq!(explorer.tool_uses, Some(1));
    assert_eq!(explorer.tokens, Some(2807));

    let said = |entries: Vec<&Entry>| -> Vec<String> {
        entries
            .into_iter()
            .map(|entry| match entry {
                Entry::Text { kind, text, .. } => format!("{kind:?}: {text}"),
                Entry::Tool {
                    name,
                    summary,
                    state,
                } => {
                    let done = matches!(
                        state,
                        ToolState::Done {
                            is_error: false,
                            ..
                        }
                    );
                    format!(
                        "{name}: {summary}{}",
                        if done { "" } else { " (unfinished)" }
                    )
                }
                Entry::TurnEnd(_) => "(turn ended)".into(),
                other => format!("{other:?}"),
            })
            .collect()
    };
    let entries = |node: usize| tree.node(node).transcript.items().iter().map(|i| &i.entry);
    assert_eq!(
        said(entries(tree.root().children[0]).collect()),
        [
            "Reasoning: List the files.",
            "Shell: ls",
            "Assistant: There are two files: pager.py splits lists into pages, README.md describes it.",
        ]
    );
    assert_eq!(
        said(entries(ROOT).collect()),
        [
            "Assistant: I will have the explorer look at the files while I plan.",
            "Agent: Started list files on gpt-6-luna",
            "Agents: Waiting for workers to report",
            "Agent: list files reported back",
            "Assistant: The explorer found two files: pager.py and README.md.",
            "(turn ended)",
        ]
    );
}

#[test]
fn a_captured_edit_that_is_denied_is_reported_as_not_made() {
    let out = replay(EDIT_DENIED, &spec(), false, |_, _, _| {});

    let request = out
        .events
        .iter()
        .find_map(|event| match event {
            AgentEvent::PermissionRequest(request) => Some(request),
            _ => None,
        })
        .unwrap();
    assert_eq!(request.tool, "Edit");
    assert_eq!(request.summary, "New file CHANGELOG.md");
    // Exactly what would be written, so the person can judge it.
    assert_eq!(
        request.detail,
        "New file CHANGELOG.md\n+ # Changelog\n+ \n+ - First entry"
    );

    assert_eq!(
        out.replies.last().unwrap(),
        &json!({ "id": 0, "result": { "decision": "decline" } })
    );
    let call = request.tool_call_id.clone().unwrap();
    assert!(out.events.contains(&AgentEvent::ToolResult {
        id: call,
        output: "Not changed: it was not allowed.".into(),
        is_error: true,
    }));
    // A denial is not a failure: the agent carries on and the turn ends normally.
    assert!(matches!(
        out.events.last(),
        Some(AgentEvent::TurnFinished(TurnSummary {
            outcome: TurnOutcome::Completed,
            ..
        }))
    ));
}

#[test]
fn a_captured_interrupt_stops_every_agent_that_is_working() {
    let mut interrupted = false;
    let out = replay(INTERRUPT, &spec(), true, |line, decoder, out| {
        // The recording was interrupted while the sub-agent's command ran: just before the
        // answers to the two requests that stopped it.
        if !interrupted && line["id"].as_u64().is_some_and(|id| id >= 5) {
            interrupted = true;
            decoder.command(AgentCommand::Interrupt, out);
        }
    });
    assert!(interrupted);

    let root = out
        .events
        .iter()
        .find_map(|event| match event {
            AgentEvent::SessionStarted(info) => Some(info.session_id.as_str()),
            _ => None,
        })
        .unwrap();
    let sub = "01a23416-d345-76c1-8ed5-b7aefec30987";
    let mut stopped: Vec<&str> = out
        .replies
        .iter()
        .filter(|reply| reply["method"] == "turn/interrupt")
        .map(|reply| reply["params"]["threadId"].as_str().unwrap())
        .collect();
    stopped.sort_unstable();
    let mut both = [root, sub];
    both.sort_unstable();
    assert_eq!(stopped, both, "the architect and its sub-agent");

    // Codex leaves a stopped turn's command running, so it is asked which those are and to end
    // the one the sub-agent was in the middle of.
    let sent = |method: &str| -> Vec<&Value> {
        out.replies
            .iter()
            .filter(|reply| reply["method"] == method)
            .map(|reply| &reply["params"])
            .collect()
    };
    assert_eq!(
        sent("thread/backgroundTerminals/list"),
        [&json!({ "threadId": sub })],
        "only the thread that had a command running"
    );
    assert_eq!(
        sent("thread/backgroundTerminals/terminate"),
        [&json!({ "threadId": sub, "processId": "72292" })]
    );
    // The command then being reported as failed changes nothing: its turn is already over.
    let results = out
        .events
        .iter()
        .filter(
            |event| matches!(event, AgentEvent::ToolResult { id, .. } if id.starts_with("exec-")),
        )
        .count();
    assert_eq!(results, 0);

    assert!(out.events.contains(&AgentEvent::SubagentFinished {
        id: sub.into(),
        outcome: SubagentOutcome::Stopped,
    }));
    // In whichever order the two endings arrive.
    assert!(out.events.iter().any(|event| matches!(
        event,
        AgentEvent::TurnFinished(TurnSummary {
            outcome: TurnOutcome::Interrupted,
            ..
        })
    )));
}

// ---------------------------------------------------------------------- starting up

#[test]
fn not_being_logged_in_ends_the_session_with_what_to_do() {
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    open(&mut decoder, &mut out, Value::Null);

    assert!(out.close);
    assert_eq!(notices(&out).len(), 1);
    assert_eq!(notices(&out)[0].0, NoticeLevel::Error);
    assert!(notices(&out)[0].1.contains("Codex is not signed in"));
    assert!(!methods(&out).contains(&"thread/start"));

    // Nothing more is said or sent once it is over.
    let mut after = Output::default();
    decoder.command(AgentCommand::Prompt("hello".into()), &mut after);
    feed(
        &mut decoder,
        &mut after,
        json!({ "id": 3, "result": { "thread": { "id": THREAD } } }),
    );
    assert!(after.events.is_empty() && after.replies.is_empty());
}

#[test]
fn a_custom_model_provider_needs_no_login() {
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    decoder.start(&mut out);
    feed(&mut decoder, &mut out, json!({ "id": 1, "result": {} }));
    feed(
        &mut decoder,
        &mut out,
        json!({ "id": 2, "result": { "account": null, "requiresOpenaiAuth": false } }),
    );
    assert!(!out.close);
    assert_eq!(methods(&out).last(), Some(&"thread/start"));
}

#[test]
fn a_chatgpt_login_is_reported_as_the_subscription() {
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    open(
        &mut decoder,
        &mut out,
        json!({ "type": "chatgpt", "email": null, "planType": "plus" }),
    );
    let Some(AgentEvent::SessionStarted(info)) = out.events.last() else {
        panic!("{:?}", out.events);
    };
    assert_eq!(info.auth, Auth::Login);
    assert_eq!(info.session_id, THREAD);
    assert_eq!(info.model.as_deref(), Some("gpt-big"));
    assert_eq!(info.provider_version.as_deref(), Some("0.172.0"));
}

#[test]
fn an_api_key_login_is_refused_unless_allowed() {
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    open(&mut decoder, &mut out, json!({ "type": "apiKey" }));
    assert!(out.close);
    assert!(notices(&out)[0].1.contains("billed per token"));
    assert!(!methods(&out).contains(&"thread/start"));

    let mut decoder = Decoder::new(Opening::new(&spec(), None, false));
    let mut out = Output::default();
    open(&mut decoder, &mut out, json!({ "type": "apiKey" }));
    assert!(!out.close);
    let Some(AgentEvent::SessionStarted(info)) = out.events.last() else {
        panic!("{:?}", out.events);
    };
    // The interface shows this in red, so nobody is billed without knowing.
    assert_eq!(info.auth, Auth::ApiKey("the Codex CLI's own login".into()));
}

#[test]
fn each_permission_mode_becomes_a_sandbox_and_an_approval_policy() {
    let opened_with = |mode| {
        let spec = AgentSpec {
            permission_mode: mode,
            ..spec()
        };
        let mut decoder = decoder(&spec);
        let mut out = Output::default();
        open(&mut decoder, &mut out, json!({ "type": "chatgpt" }));
        let params = &out.replies[3]["params"];
        (
            params["approvalPolicy"].as_str().unwrap().to_owned(),
            params["sandbox"].as_str().unwrap().to_owned(),
        )
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(
        opened_with(PermissionMode::Default),
        pair("on-request", "read-only")
    );
    assert_eq!(
        opened_with(PermissionMode::AcceptEdits),
        pair("on-request", "workspace-write")
    );
    // Used for copies that only answer questions: nothing can change and nothing is asked.
    assert_eq!(
        opened_with(PermissionMode::Plan),
        pair("never", "read-only")
    );
    assert_eq!(
        opened_with(PermissionMode::Bypass),
        pair("never", "danger-full-access")
    );
}

#[test]
fn a_new_conversation_carries_the_model_and_instructions() {
    let spec = AgentSpec {
        model: Some("gpt-big".into()),
        ..spec()
    };
    let mut decoder = Decoder::new(Opening::new(&spec, Some("Lead the team.".into()), true));
    let mut out = Output::default();
    open(&mut decoder, &mut out, json!({ "type": "chatgpt" }));
    assert_eq!(out.replies[3]["method"], "thread/start");
    assert_eq!(
        out.replies[3]["params"],
        json!({
            "cwd": "/work/pager",
            "approvalPolicy": "on-request",
            "sandbox": "read-only",
            "model": "gpt-big",
            "developerInstructions": "Lead the team.",
        })
    );
}

#[test]
fn continuing_and_copying_a_conversation_use_their_own_requests() {
    let opening_request = |fork: bool| {
        let spec = AgentSpec {
            resume: Some("earlier".into()),
            fork,
            ephemeral: fork,
            ..spec()
        };
        let mut decoder = Decoder::new(Opening::new(&spec, Some("Lead the team.".into()), true));
        let mut out = Output::default();
        open(&mut decoder, &mut out, json!({ "type": "chatgpt" }));
        out.replies[3].clone()
    };

    let resumed = opening_request(false);
    assert_eq!(resumed["method"], "thread/resume");
    assert_eq!(resumed["params"]["threadId"], "earlier");
    // The conversation already has its instructions; Codex would ignore new ones here.
    assert!(resumed["params"].get("developerInstructions").is_none());

    let copied = opening_request(true);
    assert_eq!(copied["method"], "thread/fork");
    assert_eq!(copied["params"]["threadId"], "earlier");
    assert_eq!(copied["params"]["ephemeral"], true);
}

#[test]
fn tool_servers_are_said_however_the_conversation_is_opened() {
    use crate::agent::Transport;
    let servers = vec![
        ToolServer::own("arbor", "http://127.0.0.1:4000/mcp", "s3cret", 150),
        ToolServer {
            name: "notes".into(),
            transport: Transport::Command {
                program: "notes-server".into(),
                args: vec!["--root".into(), "/home/me/notes".into()],
                env: vec![("NOTES_KEY".into(), "k3y".into())],
            },
            trusted: false,
            call_timeout_secs: 150,
        },
    ];
    let opening_request = |resume: Option<&str>, fork: bool, servers: &[ToolServer]| {
        let spec = AgentSpec {
            resume: resume.map(str::to_owned),
            fork,
            tool_servers: servers.to_vec(),
            ..spec()
        };
        let mut decoder = decoder(&spec);
        let mut out = Output::default();
        open(&mut decoder, &mut out, json!({ "type": "chatgpt" }));
        out.replies[3].clone()
    };
    // New, continued or copied: the servers belong to this run of the conversation, and a
    // conversation that is reopened does not bring the ones it had.
    for (method, resume, fork) in [
        ("thread/start", None, false),
        ("thread/resume", Some("earlier"), false),
        ("thread/fork", Some("earlier"), true),
    ] {
        let request = opening_request(resume, fork, &servers);
        assert_eq!(request["method"], method);
        assert_eq!(
            request["params"]["config"],
            json!({ "mcp_servers": {
                "arbor": {
                    "url": "http://127.0.0.1:4000/mcp",
                    "http_headers": { "Authorization": "Bearer s3cret" },
                    "tool_timeout_sec": 180,
                    "startup_timeout_sec": 30,
                    "default_tools_approval_mode": "approve",
                },
                "notes": {
                    "command": "notes-server",
                    "args": ["--root", "/home/me/notes"],
                    "env": { "NOTES_KEY": "k3y" },
                    "tool_timeout_sec": 180,
                    "startup_timeout_sec": 30,
                    "default_tools_approval_mode": "writes",
                },
            } }),
            "{method}"
        );
    }
    // With none, Codex's own settings are left exactly as they are.
    assert!(
        opening_request(None, false, &[])["params"]
            .get("config")
            .is_none()
    );
}

#[test]
fn a_conversation_that_cannot_be_reopened_says_so_and_ends() {
    let spec = AgentSpec {
        resume: Some("gone".into()),
        ..spec()
    };
    let mut decoder = decoder(&spec);
    let mut out = Output::default();
    decoder.start(&mut out);
    feed(&mut decoder, &mut out, json!({ "id": 1, "result": {} }));
    feed(
        &mut decoder,
        &mut out,
        json!({ "id": 2, "result": { "account": { "type": "chatgpt" }, "requiresOpenaiAuth": true } }),
    );
    feed(
        &mut decoder,
        &mut out,
        json!({ "id": 3, "error": { "code": -32600, "message": "no rollout found for thread id gone" } }),
    );
    assert!(out.close);
    assert_eq!(
        notices(&out)[0].1,
        "Codex could not reopen the earlier conversation: no rollout found for thread id gone."
    );
}

// ---------------------------------------------------------------------- messages and turns

#[test]
fn messages_sent_before_the_conversation_opens_wait_for_it() {
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("first".into()), &mut out);
    decoder.command(AgentCommand::Prompt("second".into()), &mut out);
    assert!(out.replies.is_empty());
    assert_eq!(out.events, [AgentEvent::TurnStarted], "said once");

    open(&mut decoder, &mut out, json!({ "type": "chatgpt" }));
    let sent: Vec<&str> = out
        .replies
        .iter()
        .filter(|reply| reply["method"] == "turn/start")
        .map(|reply| reply["params"]["input"][0]["text"].as_str().unwrap())
        .collect();
    assert_eq!(sent, ["first", "second"]);
}

#[test]
fn a_message_sent_while_working_joins_the_turn() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    feed(
        &mut decoder,
        &mut out,
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": "t1" } }),
        ),
    );
    decoder.command(AgentCommand::Prompt("also this".into()), &mut out);

    // Codex adds a message to the turn under way, so there is one turn, not two.
    assert_eq!(out.events, [AgentEvent::TurnStarted]);
    assert_eq!(methods(&out), ["turn/start", "turn/start"]);
}

#[test]
fn a_turn_codex_begins_by_itself_is_reported() {
    let mut decoder = opened(&spec());
    let out = after(
        &mut decoder,
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": "t1" } }),
        ),
    );
    assert_eq!(out.events, [AgentEvent::TurnStarted]);
}

#[test]
fn a_message_codex_refuses_ends_the_turn_it_never_began() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    let id = out.replies[0]["id"].clone();
    feed(
        &mut decoder,
        &mut out,
        json!({ "id": id, "error": { "code": -32600, "message": "thread is archived" } }),
    );
    assert_eq!(out.events[0], AgentEvent::TurnStarted);
    assert_eq!(
        notices(&out)[0].1,
        "Codex did not take that message: thread is archived."
    );
    assert!(matches!(
        out.events.last(),
        Some(AgentEvent::TurnFinished(TurnSummary { outcome: TurnOutcome::Failed(why), .. }))
            if why == "thread is archived"
    ));

    // Refused while a turn is under way, that turn still ends by itself.
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    feed(
        &mut decoder,
        &mut out,
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": "t1" } }),
        ),
    );
    decoder.command(AgentCommand::Prompt("more".into()), &mut out);
    let id = out.replies[1]["id"].clone();
    feed(
        &mut decoder,
        &mut out,
        json!({ "id": id, "error": { "message": "busy" } }),
    );
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, AgentEvent::TurnFinished(_)))
    );
}

#[test]
fn a_failed_turn_carries_the_reason() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    feed(
        &mut decoder,
        &mut out,
        told(
            "turn/completed",
            json!({ "threadId": THREAD, "turn": {
                "id": "t1", "status": "failed", "durationMs": 1200,
                "error": { "message": "You've hit your usage limit.", "additionalDetails": "Try again at 5pm." },
            } }),
        ),
    );
    assert_eq!(
        out.events.last(),
        Some(&AgentEvent::TurnFinished(TurnSummary {
            outcome: TurnOutcome::Failed("You've hit your usage limit. (Try again at 5pm.)".into()),
            duration_ms: Some(1200),
            session_cost_usd: None,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
        }))
    );
}

#[test]
fn a_turns_tokens_are_what_it_added_to_the_conversations_total() {
    let mut decoder = opened(&spec());
    let usage = |input: u64, output: u64| {
        told(
            "thread/tokenUsage/updated",
            json!({ "threadId": THREAD, "tokenUsage": { "total": {
                "inputTokens": input, "outputTokens": output, "totalTokens": input + output,
            } } }),
        )
    };
    let turn = |id: &str, method: &str| {
        told(
            method,
            json!({ "threadId": THREAD, "turn": { "id": id, "status": "completed" } }),
        )
    };
    let mut out = Output::default();
    for message in [
        turn("t1", "turn/started"),
        usage(1000, 50),
        turn("t1", "turn/completed"),
        turn("t2", "turn/started"),
        usage(1800, 90),
        usage(2500, 120),
        turn("t2", "turn/completed"),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    let used: Vec<(u64, u64)> = out
        .events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::TurnFinished(summary) => {
                Some((summary.input_tokens, summary.output_tokens))
            }
            _ => None,
        })
        .collect();
    assert_eq!(used, [(1000, 50), (1500, 70)]);
}

#[test]
fn an_interrupt_before_the_turn_is_known_is_sent_once_it_is() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    decoder.command(AgentCommand::Interrupt, &mut out);
    assert_eq!(methods(&out), ["turn/start"], "nothing to stop it by yet");

    feed(
        &mut decoder,
        &mut out,
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": "t1" } }),
        ),
    );
    let stop = out.replies.last().unwrap();
    assert_eq!(stop["method"], "turn/interrupt");
    assert_eq!(
        stop["params"],
        json!({ "threadId": THREAD, "turnId": "t1" })
    );

    // With nothing asked for, there is nothing to interrupt.
    let mut idle = opened(&spec());
    let mut out = Output::default();
    idle.command(AgentCommand::Interrupt, &mut out);
    feed(
        &mut idle,
        &mut out,
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": "t9" } }),
        ),
    );
    assert!(methods(&out).is_empty());
}

/// A decoder in the middle of a turn that is running the command `running`.
fn mid_command(running: &str) -> Decoder {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    feed(
        &mut decoder,
        &mut out,
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": "t1" } }),
        ),
    );
    feed(
        &mut decoder,
        &mut out,
        item(
            "item/started",
            THREAD,
            json!({ "type": "commandExecution", "id": running, "command": "/bin/bash -lc 'make watch'",
                    "cwd": "/work/pager", "status": "inProgress" }),
        ),
    );
    decoder
}

fn turn_ends(status: &str) -> Value {
    told(
        "turn/completed",
        json!({ "threadId": THREAD, "turn": { "id": "t1", "status": status } }),
    )
}

#[test]
fn stopping_a_turn_ends_the_command_it_was_running_and_no_other() {
    let mut decoder = mid_command("c2");
    let mut out = Output::default();
    decoder.command(AgentCommand::Interrupt, &mut out);
    feed(&mut decoder, &mut out, turn_ends("interrupted"));
    let asked = out.replies.last().unwrap().clone();
    assert_eq!(asked["method"], "thread/backgroundTerminals/list");
    assert_eq!(asked["params"], json!({ "threadId": THREAD }));

    // A server the agent started on purpose in an earlier turn is still running too.
    let out = after(
        &mut decoder,
        json!({ "id": asked["id"], "result": { "data": [
            { "itemId": "c1", "processId": "501", "command": "npm run dev", "cwd": "/work/pager" },
            { "itemId": "c2", "processId": "502", "command": "make watch", "cwd": "/work/pager" },
        ], "nextCursor": null } }),
    );
    assert_eq!(out.replies.len(), 1);
    assert_eq!(
        out.replies[0]["method"],
        "thread/backgroundTerminals/terminate"
    );
    assert_eq!(
        out.replies[0]["params"],
        json!({ "threadId": THREAD, "processId": "502" })
    );
}

#[test]
fn a_turn_nobody_stopped_keeps_its_commands() {
    let mut decoder = mid_command("c1");
    let out = after(&mut decoder, turn_ends("completed"));
    assert!(methods(&out).is_empty(), "{:?}", out.replies);

    // And stopping a turn that had nothing running asks for nothing.
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    feed(
        &mut decoder,
        &mut out,
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": "t1" } }),
        ),
    );
    decoder.command(AgentCommand::Interrupt, &mut out);
    feed(&mut decoder, &mut out, turn_ends("interrupted"));
    assert_eq!(methods(&out), ["turn/start", "turn/interrupt"]);
}

#[test]
fn a_stop_that_came_too_late_does_not_carry_over_to_the_next_turn() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    let started = |id: &str| {
        told(
            "turn/started",
            json!({ "threadId": THREAD, "turn": { "id": id } }),
        )
    };
    decoder.command(AgentCommand::Prompt("go".into()), &mut out);
    feed(&mut decoder, &mut out, started("t1"));
    // Stopped just as the turn was ending by itself, with nothing running.
    decoder.command(AgentCommand::Interrupt, &mut out);
    feed(&mut decoder, &mut out, turn_ends("completed"));

    // The next turn ends by itself too, this time with a command it left going.
    decoder.command(AgentCommand::Prompt("again".into()), &mut out);
    feed(&mut decoder, &mut out, started("t2"));
    feed(
        &mut decoder,
        &mut out,
        item(
            "item/started",
            THREAD,
            json!({ "type": "commandExecution", "id": "c1", "command": "npm run dev", "status": "inProgress" }),
        ),
    );
    let out = after(&mut decoder, turn_ends("completed"));
    assert!(methods(&out).is_empty(), "{:?}", out.replies);
}

#[test]
fn a_codex_that_cannot_end_commands_says_so_once() {
    let mut decoder = mid_command("c1");
    let mut out = Output::default();
    for round in 0..2 {
        if round == 1 {
            // A second turn, stopped the same way.
            decoder.command(AgentCommand::Prompt("again".into()), &mut out);
            feed(
                &mut decoder,
                &mut out,
                told(
                    "turn/started",
                    json!({ "threadId": THREAD, "turn": { "id": "t1" } }),
                ),
            );
            feed(
                &mut decoder,
                &mut out,
                item(
                    "item/started",
                    THREAD,
                    json!({ "type": "commandExecution", "id": "c2", "command": "ls", "status": "inProgress" }),
                ),
            );
        }
        decoder.command(AgentCommand::Interrupt, &mut out);
        feed(&mut decoder, &mut out, turn_ends("interrupted"));
        let id = out.replies.last().unwrap()["id"].clone();
        feed(
            &mut decoder,
            &mut out,
            json!({ "id": id, "error": { "code": -32601, "message": "Method not found" } }),
        );
    }
    let warnings = notices(&out);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].1.contains("may still be running"));
}

#[test]
fn a_problem_being_retried_shows_as_what_is_happening_not_as_an_error() {
    let mut decoder = opened(&spec());
    let out = after(
        &mut decoder,
        told(
            "error",
            json!({ "threadId": THREAD, "willRetry": true, "error": { "message": "Reconnecting... 2/5" } }),
        ),
    );
    assert_eq!(
        out.events,
        [AgentEvent::Activity(Some("Reconnecting... 2/5".into()))]
    );
    // One that ends the turn is reported with the turn, not twice.
    let out = after(
        &mut decoder,
        told(
            "error",
            json!({ "threadId": THREAD, "willRetry": false, "error": { "message": "gave up" } }),
        ),
    );
    assert!(out.events.is_empty());
}

#[test]
fn reasoning_in_several_parts_reads_as_paragraphs() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    let part = |method: &str, extra: Value| {
        let mut params = json!({ "threadId": THREAD, "itemId": "rs1" });
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        told(method, params)
    };
    for message in [
        part(
            "item/reasoning/summaryPartAdded",
            json!({ "summaryIndex": 0 }),
        ),
        part(
            "item/reasoning/summaryTextDelta",
            json!({ "delta": "First.", "summaryIndex": 0 }),
        ),
        part(
            "item/reasoning/summaryPartAdded",
            json!({ "summaryIndex": 1 }),
        ),
        part(
            "item/reasoning/summaryTextDelta",
            json!({ "delta": "Second.", "summaryIndex": 1 }),
        ),
        told(
            "item/completed",
            json!({ "threadId": THREAD, "item": { "type": "reasoning", "id": "rs1", "summary": ["First.", "Second."], "content": [] } }),
        ),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    assert_eq!(
        out.events,
        [
            delta("rs1", TextKind::Reasoning, "First."),
            delta("rs1", TextKind::Reasoning, "\n\n"),
            delta("rs1", TextKind::Reasoning, "Second."),
            text("rs1", TextKind::Reasoning, "First.\n\nSecond."),
        ]
    );

    // Reasoning that was not summarised leaves no empty block behind.
    let out = after(
        &mut decoder,
        told(
            "item/completed",
            json!({ "threadId": THREAD, "item": { "type": "reasoning", "id": "rs2", "summary": [], "content": [] } }),
        ),
    );
    assert!(out.events.is_empty());
}

// ---------------------------------------------------------------------- tools

fn item(method: &str, thread: &str, item: Value) -> Value {
    told(
        method,
        json!({ "threadId": thread, "turnId": "t1", "item": item }),
    )
}

#[test]
fn a_command_that_fails_says_how() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    let command = |status: &str, code: Value, output: Value| {
        json!({ "type": "commandExecution", "id": "c1", "command": "/bin/bash -lc 'cargo test'",
                "cwd": "/work/pager", "status": status, "exitCode": code, "aggregatedOutput": output })
    };
    feed(
        &mut decoder,
        &mut out,
        item(
            "item/started",
            THREAD,
            command("inProgress", Value::Null, Value::Null),
        ),
    );
    feed(
        &mut decoder,
        &mut out,
        item(
            "item/completed",
            THREAD,
            command("failed", json!(101), json!("1 test failed")),
        ),
    );
    assert_eq!(
        out.events.last(),
        Some(&AgentEvent::ToolResult {
            id: "c1".into(),
            output: "1 test failed\n(exit code 101)".into(),
            is_error: true,
        })
    );
}

#[test]
fn a_result_without_its_call_is_dropped() {
    let mut decoder = opened(&spec());
    let out = after(
        &mut decoder,
        item(
            "item/completed",
            THREAD,
            json!({ "type": "commandExecution", "id": "c9", "command": "ls", "status": "completed", "exitCode": 0 }),
        ),
    );
    assert!(out.events.is_empty());
}

#[test]
fn the_applications_own_tools_read_as_plain_words() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    let call = |status: &str, result: Value| {
        json!({ "type": "mcpToolCall", "id": "m1", "server": "arbor", "tool": "ask_session", "status": status,
                "arguments": { "session": "2", "question": "What is the page limit?" }, "result": result, "error": null })
    };
    feed(
        &mut decoder,
        &mut out,
        item("item/started", THREAD, call("inProgress", Value::Null)),
    );
    feed(
        &mut decoder,
        &mut out,
        item(
            "item/completed",
            THREAD,
            call(
                "completed",
                json!({ "content": [{ "type": "text", "text": "At most 250." }] }),
            ),
        ),
    );
    assert_eq!(
        out.events[0],
        AgentEvent::ToolCall {
            id: "m1".into(),
            name: "Ask session".into(),
            summary: "What is the page limit?".into(),
            input: json!({ "session": "2", "question": "What is the page limit?" }),
            parent: None,
        }
    );
    assert_eq!(
        out.events.last(),
        Some(&AgentEvent::ToolResult {
            id: "m1".into(),
            output: "At most 250.".into(),
            is_error: false,
        })
    );

    // Another server's tools go by the server and then the tool, and a failure carries its
    // reason.
    let mut out = Output::default();
    let other = |status: &str, error: Value| {
        json!({ "type": "mcpToolCall", "id": "m2", "server": "github", "tool": "search", "status": status,
                "arguments": {}, "result": null, "error": error })
    };
    feed(
        &mut decoder,
        &mut out,
        item("item/started", THREAD, other("inProgress", Value::Null)),
    );
    feed(
        &mut decoder,
        &mut out,
        item(
            "item/completed",
            THREAD,
            other("failed", json!({ "message": "rate limited" })),
        ),
    );
    assert!(
        matches!(&out.events[0], AgentEvent::ToolCall { name, summary, .. }
        if name == "github: search" && summary.is_empty())
    );
    assert_eq!(
        out.events.last(),
        Some(&AgentEvent::ToolResult {
            id: "m2".into(),
            output: "rate limited".into(),
            is_error: true,
        })
    );
}

#[test]
fn a_web_search_is_shown_once_its_query_is_known() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    let search = |query: &str| json!({ "type": "webSearch", "id": "w1", "query": query, "action": { "type": "search" } });
    feed(
        &mut decoder,
        &mut out,
        item("item/started", THREAD, search("")),
    );
    assert!(out.events.is_empty());
    feed(
        &mut decoder,
        &mut out,
        item("item/completed", THREAD, search("rust lark grammar")),
    );
    assert!(
        matches!(&out.events[0], AgentEvent::ToolCall { name, summary, .. }
        if name == "Web search" && summary == "rust lark grammar")
    );
    assert!(
        matches!(out.events.last(), Some(AgentEvent::ToolResult { id, is_error: false, .. }) if id == "w1")
    );
}

#[test]
fn commands_are_shown_without_the_shell_codex_wraps_them_in() {
    assert_eq!(plain_command("/bin/bash -lc ls"), "ls");
    assert_eq!(
        plain_command("/bin/zsh -lc 'git status --short'"),
        "git status --short"
    );
    assert_eq!(
        plain_command(r#"/bin/bash -lc 'echo '\''hi'\'' > a.txt'"#),
        "echo 'hi' > a.txt"
    );
    assert_eq!(plain_command(r#"/bin/sh -c "echo \"hi\"""#), r#"echo "hi""#);
    // Anything else is left exactly as it is.
    assert_eq!(plain_command("cargo test -- -lc x"), "cargo test -- -lc x");
    assert_eq!(
        plain_command("python3 -c 'print(1)'"),
        "python3 -c 'print(1)'"
    );
}

#[test]
fn a_change_to_several_files_names_them_all_for_whoever_approves() {
    let changes = json!([
        { "path": "/work/pager/a.py", "kind": { "type": "update", "move_path": "/work/pager/b.py" }, "diff": "@@ -1 +1 @@\n-x\n+y\n" },
        { "path": "/work/pager/old.py", "kind": { "type": "delete" }, "diff": "gone\n" },
        { "path": "/elsewhere/new.py", "kind": { "type": "add" }, "diff": "fresh\n" },
    ]);
    let (summary, detail) = describe_changes(&changes, Some("/work/pager"));
    assert_eq!(summary, "a.py and 2 more");
    assert_eq!(
        detail,
        "Change a.py (moved to b.py)\n@@ -1 +1 @@\n-x\n+y\n\n\
         Delete old.py\n- gone\n\n\
         New file /elsewhere/new.py\n+ fresh"
    );
}

// ---------------------------------------------------------------------- approvals

fn asks(id: u64, method: &str, params: Value) -> Value {
    json!({ "id": id, "method": method, "params": params })
}

fn request_ids(out: &Output) -> Vec<String> {
    out.events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::PermissionRequest(request) => Some(request.id.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_applications_own_tools_are_approved_without_asking_anyone() {
    let spec = AgentSpec {
        tool_servers: vec![ToolServer::own("arbor", "http://127.0.0.1:1/mcp", "t", 150)],
        ..spec()
    };
    let mut decoder = opened(&spec);
    let ask = |server: &str| {
        asks(
            7,
            "mcpServer/elicitation/request",
            json!({ "threadId": THREAD, "serverName": server, "mode": "form",
                    "message": "Allow the server to run tool \"search\"?",
                    "_meta": { "codex_approval_kind": "mcp_tool_call", "tool_name": "search", "tool_params": { "q": "x" } } }),
        )
    };

    let out = after(&mut decoder, ask("arbor"));
    assert!(out.events.is_empty());
    assert_eq!(out.replies[0]["id"], 7);
    assert_eq!(out.replies[0]["result"]["action"], "accept");

    // So are those of a server the person set up and said need not be asked about. One they
    // left to be asked about is put to them like anyone else's.
    let theirs = |name: &str, trusted: bool| ToolServer {
        name: name.into(),
        transport: crate::agent::Transport::Http {
            url: "https://example.test/mcp".into(),
            headers: Vec::new(),
        },
        trusted,
        call_timeout_secs: 150,
    };
    let mut set_up = opened(&AgentSpec {
        tool_servers: vec![theirs("notes", true), theirs("linear", false)],
        ..super::tests::spec()
    });
    let out = after(&mut set_up, ask("notes"));
    assert!(out.events.is_empty());
    assert_eq!(out.replies[0]["result"]["action"], "accept");
    let out = after(&mut set_up, ask("linear"));
    assert!(out.replies.is_empty());
    assert!(matches!(
        out.events.first(),
        Some(AgentEvent::PermissionRequest(request)) if request.tool == "linear: search"
    ));

    // Anyone else's tools are for the person to decide on.
    let out = after(&mut decoder, ask("github"));
    assert!(out.replies.is_empty());
    let Some(AgentEvent::PermissionRequest(request)) = out.events.first() else {
        panic!("{:?}", out.events);
    };
    assert_eq!(request.tool, "github: search");
    assert_eq!(request.summary, "Allow the server to run tool \"search\"?");
    assert_eq!(request.detail, "{\n  \"q\": \"x\"\n}");

    let mut out = Output::default();
    decoder.command(
        AgentCommand::Permission {
            id: "7".into(),
            allow: true,
        },
        &mut out,
    );
    assert_eq!(
        out.replies,
        [json!({ "id": 7, "result": { "action": "accept", "content": {} } })]
    );

    let _ = after(&mut decoder, ask("github"));
    let mut out = Output::default();
    decoder.command(
        AgentCommand::Permission {
            id: "7".into(),
            allow: false,
        },
        &mut out,
    );
    assert_eq!(
        out.replies,
        [json!({ "id": 7, "result": { "action": "decline" } })]
    );
}

#[test]
fn a_form_from_a_tool_server_is_declined_and_mentioned() {
    let mut decoder = opened(&spec());
    let out = after(
        &mut decoder,
        asks(
            3,
            "mcpServer/elicitation/request",
            json!({ "threadId": THREAD, "serverName": "jira", "mode": "form", "message": "Which project?", "requestedSchema": {} }),
        ),
    );
    assert_eq!(
        out.replies,
        [json!({ "id": 3, "result": { "action": "decline" } })]
    );
    assert_eq!(notices(&out).len(), 1);
    assert!(notices(&out)[0].1.ends_with("Which project?"));
}

#[test]
fn a_request_withdrawn_before_it_is_answered_is_cancelled() {
    let mut decoder = opened(&spec());
    let ask = |id: u64| {
        asks(
            id,
            "item/commandExecution/requestApproval",
            json!({ "threadId": THREAD, "itemId": "c1", "command": "/bin/bash -lc 'rm -rf build'", "cwd": "/work/pager" }),
        )
    };

    // Codex resolves it itself, as when the turn is interrupted.
    let out = after(&mut decoder, ask(4));
    assert_eq!(request_ids(&out), ["4"]);
    let out = after(
        &mut decoder,
        told(
            "serverRequest/resolved",
            json!({ "threadId": THREAD, "requestId": 4 }),
        ),
    );
    assert_eq!(
        out.events,
        [AgentEvent::PermissionCancelled { id: "4".into() }]
    );
    let mut late = Output::default();
    decoder.command(
        AgentCommand::Permission {
            id: "4".into(),
            allow: true,
        },
        &mut late,
    );
    assert!(late.replies.is_empty(), "answering would be noise");

    // Or the turn it belonged to ends under it.
    let _ = after(&mut decoder, ask(5));
    let out = after(
        &mut decoder,
        told(
            "turn/completed",
            json!({ "threadId": THREAD, "turn": { "id": "t1", "status": "interrupted" } }),
        ),
    );
    assert_eq!(
        out.events[0],
        AgentEvent::PermissionCancelled { id: "5".into() }
    );

    // Once answered, its being resolved is not news.
    let _ = after(&mut decoder, ask(6));
    let mut answered = Output::default();
    decoder.command(
        AgentCommand::Permission {
            id: "6".into(),
            allow: false,
        },
        &mut answered,
    );
    assert_eq!(
        answered.replies,
        [json!({ "id": 6, "result": { "decision": "decline" } })]
    );
    let out = after(
        &mut decoder,
        told(
            "serverRequest/resolved",
            json!({ "threadId": THREAD, "requestId": 6 }),
        ),
    );
    assert!(out.events.is_empty());
}

#[test]
fn a_command_elsewhere_says_where_it_would_run() {
    let mut decoder = opened(&spec());
    let out = after(
        &mut decoder,
        asks(
            1,
            "item/commandExecution/requestApproval",
            json!({ "threadId": THREAD, "itemId": "c1", "command": "/bin/bash -lc 'make install\nmake clean'", "cwd": "/opt/tool" }),
        ),
    );
    let Some(AgentEvent::PermissionRequest(request)) = out.events.first() else {
        panic!("{:?}", out.events);
    };
    assert_eq!(request.summary, "make install …");
    assert_eq!(request.detail, "make install\nmake clean\n\nin /opt/tool");
}

#[test]
fn asking_for_more_access_grants_what_was_asked_or_nothing() {
    let mut decoder = opened(&spec());
    let wanted = json!({ "network": { "enabled": true } });
    let ask = asks(
        2,
        "item/permissions/requestApproval",
        json!({ "threadId": THREAD, "itemId": "p1", "cwd": "/work/pager", "permissions": wanted, "reason": "Download the dependencies" }),
    );

    let out = after(&mut decoder, ask.clone());
    let Some(AgentEvent::PermissionRequest(request)) = out.events.first() else {
        panic!("{:?}", out.events);
    };
    assert_eq!(request.tool, "More access");
    assert_eq!(request.summary, "Download the dependencies");
    assert!(request.detail.contains("\"enabled\": true"));
    let mut out = Output::default();
    decoder.command(
        AgentCommand::Permission {
            id: "2".into(),
            allow: true,
        },
        &mut out,
    );
    assert_eq!(
        out.replies,
        [json!({ "id": 2, "result": { "permissions": wanted, "scope": "turn" } })]
    );

    let _ = after(&mut decoder, ask);
    let mut out = Output::default();
    decoder.command(
        AgentCommand::Permission {
            id: "2".into(),
            allow: false,
        },
        &mut out,
    );
    assert_eq!(
        out.replies,
        [json!({ "id": 2, "result": { "permissions": {}, "scope": "turn" } })]
    );
}

#[test]
fn questions_for_the_person_are_shown_as_text() {
    let mut decoder = opened(&spec());
    let out = after(
        &mut decoder,
        asks(
            9,
            "item/tool/requestUserInput",
            json!({ "threadId": THREAD, "itemId": "q1", "isBlocking": true, "questions": [
                { "id": "a", "header": "Scope", "question": "Should the limit apply to exports too?" },
            ] }),
        ),
    );
    assert_eq!(
        out.replies,
        [json!({ "id": 9, "result": { "answers": {} } })]
    );
    assert_eq!(
        out.events,
        [text(
            "question/9",
            TextKind::Assistant,
            "Should the limit apply to exports too?"
        )]
    );
}

#[test]
fn unknown_requests_get_an_error_instead_of_silence() {
    let mut decoder = opened(&spec());
    let out = after(&mut decoder, asks(11, "attestation/generate", json!({})));
    assert!(out.events.is_empty());
    assert_eq!(out.replies[0]["id"], 11);
    assert_eq!(out.replies[0]["error"]["code"], -32601);
}

// ---------------------------------------------------------------------- sub-agents

fn activity(kind: &str, id: &str) -> Value {
    json!({ "type": "subAgentActivity", "id": id, "kind": kind, "agentThreadId": SUB,
            "agentPath": "/root/code_reviewer", "model": "gpt-small" })
}

fn sub_turn(method: &str, status: &str) -> Value {
    told(
        method,
        json!({ "threadId": SUB, "turn": { "id": "s1", "status": status, "error": { "message": "out of context" } } }),
    )
}

fn lifecycle(out: &Output) -> Vec<String> {
    out.events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::SubagentStarted { title, role, .. } => Some(format!(
                "started {title} ({})",
                role.as_deref().unwrap_or("no role")
            )),
            AgentEvent::SubagentFinished { outcome, .. } => Some(format!("finished {outcome:?}")),
            _ => None,
        })
        .collect()
}

#[test]
fn a_sub_agent_given_more_work_is_working_again() {
    let spec = AgentSpec {
        team: vec![Role {
            name: "Code-Reviewer".into(),
            description: "Reviews.".into(),
            instructions: String::new(),
            model: None,
            effort: None,
            runs_on: None,
        }],
        ..spec()
    };
    let mut decoder = opened(&spec);
    let mut out = Output::default();
    for message in [
        item("item/started", THREAD, activity("started", "a1")),
        sub_turn("turn/started", "inProgress"),
        sub_turn("turn/completed", "completed"),
        item("item/started", THREAD, activity("interacted", "a2")),
        sub_turn("turn/started", "inProgress"),
        sub_turn("turn/completed", "failed"),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    assert_eq!(
        lifecycle(&out),
        [
            // Matched to its role although task names cannot carry capitals or hyphens.
            "started Code-Reviewer (Code-Reviewer)",
            "finished Completed",
            "started Code-Reviewer (no role)",
            "finished Failed",
        ]
    );
    // Why it failed is said in its own terminal.
    assert!(out.events.contains(&AgentEvent::Text {
        item: "s1/failure".into(),
        kind: TextKind::Assistant,
        text: "Failed: out of context".into(),
        parent: Some(SUB.into()),
    }));
}

#[test]
fn a_sub_agents_report_ends_it_only_if_its_turn_already_has() {
    // The usual order: the report first, then its turn ending, which says how it went.
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    for message in [
        item("item/started", THREAD, activity("started", "a1")),
        sub_turn("turn/started", "inProgress"),
        item("item/started", THREAD, activity("completed", "a2")),
        sub_turn("turn/completed", "failed"),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    assert_eq!(
        lifecycle(&out),
        ["started code reviewer (no role)", "finished Failed"]
    );

    // Should the turn's ending never arrive, the report is still an ending.
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    for message in [
        item("item/started", THREAD, activity("started", "a1")),
        item("item/started", THREAD, activity("completed", "a2")),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    assert_eq!(
        lifecycle(&out),
        ["started code reviewer (no role)", "finished Completed"]
    );
}

#[test]
fn a_thread_nobody_announced_still_gets_a_node_and_an_ending() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    feed(
        &mut decoder,
        &mut out,
        sub_turn("turn/started", "inProgress"),
    );
    feed(
        &mut decoder,
        &mut out,
        sub_turn("turn/completed", "completed"),
    );
    assert_eq!(
        lifecycle(&out),
        ["started sub-agent (no role)", "finished Completed"]
    );
}

#[test]
fn a_sub_agents_own_sub_agent_hangs_below_it() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    feed(
        &mut decoder,
        &mut out,
        item("item/started", THREAD, activity("started", "a1")),
    );
    feed(
        &mut decoder,
        &mut out,
        item(
            "item/started",
            SUB,
            json!({ "type": "subAgentActivity", "id": "b1", "kind": "started", "agentThreadId": "thread-deep",
                    "agentPath": "/root/code_reviewer/check_tests", "model": null }),
        ),
    );
    assert!(out.events.contains(&AgentEvent::SubagentStarted {
        id: "thread-deep".into(),
        parent: Some(SUB.into()),
        role: None,
        title: "check tests".into(),
        task: None,
        model: None,
    }));
    // The note that it was started goes in the terminal of the agent that started it.
    assert!(out.events.iter().any(|event| matches!(event,
        AgentEvent::ToolCall { name, summary, parent, .. }
            if name == "Agent" && summary == "Started check tests" && parent.as_deref() == Some(SUB))));
}

#[test]
fn what_a_sub_agent_asks_and_streams_lands_on_its_own_node() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    for message in [
        item("item/started", THREAD, activity("started", "a1")),
        sub_turn("turn/started", "inProgress"),
        told(
            "item/agentMessage/delta",
            json!({ "threadId": SUB, "turnId": "s1", "itemId": "m1", "delta": "Looking" }),
        ),
        item(
            "item/started",
            SUB,
            json!({ "type": "commandExecution", "id": "c1", "command": "/bin/bash -lc 'touch a'", "status": "inProgress" }),
        ),
        asks(
            4,
            "item/commandExecution/requestApproval",
            json!({ "threadId": SUB, "itemId": "c1", "command": "/bin/bash -lc 'touch a'", "cwd": "/work/pager" }),
        ),
    ] {
        feed(&mut decoder, &mut out, message);
    }

    let mut tree = AgentTree::new("architect", &[]);
    for event in &out.events {
        tree.apply(event);
    }
    let worker = tree.root().children[0];
    assert_eq!(tree.request_owner("4"), worker);
    assert!(tree.awaiting_approval(worker) && !tree.awaiting_approval(ROOT));
    // Its words appear in its own terminal as they come, not in the architect's.
    let streamed = |node: usize| {
        tree.node(node).transcript.items().iter().any(|item| {
            matches!(&item.entry, Entry::Text { text, streaming: true, .. } if text == "Looking")
        })
    };
    assert!(streamed(worker) && !streamed(ROOT));
}

#[test]
fn task_names_are_matched_to_the_longest_role_that_fits() {
    let spec = AgentSpec {
        team: ["test", "test-writer", "Explorer"]
            .into_iter()
            .map(|name| Role {
                name: name.into(),
                description: "x".into(),
                instructions: String::new(),
                model: None,
                effort: None,
                runs_on: None,
            })
            .collect(),
        ..spec()
    };
    let decoder = decoder(&spec);
    let matched = |task: &str| {
        let (role, title) = decoder.role_and_title(task);
        (role.unwrap_or_default(), title)
    };
    let pair = |role: &str, title: &str| (role.to_owned(), title.to_owned());
    assert_eq!(
        matched("test_writer_add_cases"),
        pair("test-writer", "add cases")
    );
    assert_eq!(matched("test_run_suite"), pair("test", "run suite"));
    assert_eq!(matched("explorer"), pair("Explorer", "Explorer"));
    // `testing` is not the `test` role: a role's name must be a whole word of the task's.
    assert_eq!(matched("testing_things"), pair("", "testing things"));
    assert_eq!(task_prefix("Code-Reviewer 2"), "code_reviewer_2");
}

// ---------------------------------------------------------------------- everything else

#[test]
fn limits_asked_for_are_read_as_those_reported_in_passing() {
    // As 0.173 answers `account/rateLimits/read` on a free plan: one window of thirty days.
    let answer = json!({ "rateLimits": {
        "limitId": "codex",
        "primary": { "usedPercent": 4, "windowDurationMins": 43_200, "resetsAt": 1_798_828_942 },
        "secondary": null,
        "rateLimitReachedType": null,
    } });
    assert_eq!(
        limits_from(&answer["rateLimits"]),
        Some(RateLimit {
            status: None,
            windows: vec![RateWindow {
                name: "43200_minutes".into(),
                utilization: Some(0.04),
                resets_at: Some(1_798_828_942),
                label: None,
                group: None,
            }],
        })
    );
    assert_eq!(
        limits_from(&json!({ "primary": null, "secondary": null })),
        None
    );
}

#[test]
fn subscription_limits_are_reported_by_the_windows_they_cover() {
    let mut decoder = opened(&spec());
    let out = after(
        &mut decoder,
        told(
            "account/rateLimits/updated",
            json!({ "rateLimits": {
                "primary": { "usedPercent": 42, "windowDurationMins": 300, "resetsAt": 1_800_000_000 },
                "secondary": { "usedPercent": 7, "windowDurationMins": 10_080, "resetsAt": null },
                "rateLimitReachedType": null,
            } }),
        ),
    );
    assert_eq!(
        out.events,
        [AgentEvent::RateLimit(RateLimit {
            status: None,
            windows: vec![
                RateWindow {
                    name: "five_hour".into(),
                    utilization: Some(0.42),
                    resets_at: Some(1_800_000_000),
                    label: None,
                    group: None,
                },
                RateWindow {
                    name: "seven_day".into(),
                    utilization: Some(0.07),
                    resets_at: None,
                    label: None,
                    group: None,
                },
            ],
        })]
    );

    // Without a login Codex still sends the shape of a report, with nothing in it.
    let out = after(
        &mut decoder,
        told(
            "account/rateLimits/updated",
            json!({ "rateLimits": { "primary": null, "secondary": null } }),
        ),
    );
    assert!(out.events.is_empty());
}

#[test]
fn warnings_are_passed_on() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    for message in [
        told(
            "warning",
            json!({ "message": "The sandbox could not be set up." }),
        ),
        told(
            "configWarning",
            json!({ "summary": "Unknown key `modle`", "details": "line 3" }),
        ),
        told(
            "mcpServer/startupStatus/updated",
            json!({ "name": "arbor", "status": "failed", "error": "connection refused" }),
        ),
        told(
            "mcpServer/startupStatus/updated",
            json!({ "name": "arbor", "status": "ready" }),
        ),
        told(
            "model/rerouted",
            json!({ "threadId": THREAD, "fromModel": "gpt-big", "toModel": "gpt-small" }),
        ),
        told("thread/realtime/started", json!({})),
    ] {
        feed(&mut decoder, &mut out, message);
    }
    assert_eq!(
        notices(&out),
        [
            (NoticeLevel::Warn, "The sandbox could not be set up."),
            (
                NoticeLevel::Warn,
                "Codex configuration: Unknown key `modle` (line 3)"
            ),
            (
                NoticeLevel::Warn,
                "Codex could not reach the \"arbor\" tools: connection refused"
            ),
            (
                NoticeLevel::Info,
                "Codex answered with gpt-small instead of gpt-big."
            ),
        ]
    );
}

#[test]
fn output_that_is_not_the_protocol_is_surfaced_not_dropped() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.line("thread 'main' panicked at src/main.rs", &mut out);
    decoder.line("   ", &mut out);
    assert_eq!(
        notices(&out),
        [(NoticeLevel::Warn, "thread 'main' panicked at src/main.rs")]
    );
}

#[test]
fn images_go_to_codex_as_the_files_they_are() {
    let image = crate::agent::Attached {
        path: PathBuf::from("/kept/images/0123456789abcdef0123456789abcdef.png"),
        media_type: "image/png",
    };
    let prompt = || {
        AgentCommand::Prompt(Prompt {
            text: "What is wrong here?".into(),
            images: vec![image.clone()],
        })
    };
    let input = json!([
        { "type": "text", "text": "What is wrong here?" },
        { "type": "localImage", "path": "/kept/images/0123456789abcdef0123456789abcdef.png" },
    ]);

    // Said before the conversation is open, it is sent with its images once it is.
    let mut decoder = decoder(&spec());
    let mut out = Output::default();
    decoder.command(prompt(), &mut out);
    open(
        &mut decoder,
        &mut out,
        json!({ "type": "chatgpt", "email": null, "planType": "plus" }),
    );
    let turn = out
        .replies
        .iter()
        .find(|sent| sent["method"] == "turn/start")
        .unwrap();
    assert_eq!(turn["params"]["input"], input);

    let mut out = Output::default();
    decoder.command(prompt(), &mut out);
    assert_eq!(out.replies[0]["params"]["input"], input);
}

#[test]
fn permissions_changed_as_it_runs_go_with_the_next_turn() {
    let mut decoder = opened(&spec());
    let mut out = Output::default();
    decoder.command(AgentCommand::Prompt("Add search".into()), &mut out);
    // Until they are changed, a turn runs under what the conversation was opened with.
    assert_eq!(out.replies[0]["method"], "turn/start");
    assert!(out.replies[0]["params"]["sandboxPolicy"].is_null());

    decoder.command(
        AgentCommand::SetPermissionMode(PermissionMode::Bypass),
        &mut out,
    );
    // What the turn under way then asks is allowed without the person.
    let out = after(
        &mut decoder,
        asks(
            4,
            "item/commandExecution/requestApproval",
            json!({ "threadId": THREAD, "itemId": "c1", "command": "make deploy", "cwd": "/work/pager" }),
        ),
    );
    assert!(out.events.is_empty());
    assert_eq!(
        out.replies,
        [json!({ "id": 4, "result": { "decision": "accept" } })]
    );

    let turn = |decoder: &mut Decoder| {
        let mut out = Output::default();
        decoder.command(AgentCommand::Prompt("And filters".into()), &mut out);
        out.replies[0]["params"].clone()
    };
    let params = turn(&mut decoder);
    assert_eq!(params["approvalPolicy"], "never");
    assert_eq!(
        params["sandboxPolicy"],
        json!({ "type": "dangerFullAccess" })
    );

    // Back to asking, it asks the person again.
    decoder.command(
        AgentCommand::SetPermissionMode(PermissionMode::AcceptEdits),
        &mut Output::default(),
    );
    let params = turn(&mut decoder);
    assert_eq!(params["approvalPolicy"], "on-request");
    assert_eq!(params["sandboxPolicy"], json!({ "type": "workspaceWrite" }));
    let out = after(
        &mut decoder,
        asks(
            5,
            "item/commandExecution/requestApproval",
            json!({ "threadId": THREAD, "itemId": "c2", "command": "make deploy", "cwd": "/work/pager" }),
        ),
    );
    assert_eq!(request_ids(&out), ["5"]);
}
