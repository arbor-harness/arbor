//! The follower against steps as Antigravity 1.5.23 wrote them for real sub-agents, cut short.

use serde_json::{Value, json};

use super::*;
use crate::event::AgentEvent;

const SESSION: &str = "6c6a776f-4e91";
const CONVERSATION: &str = "8b4b230a-5173";
const BRIEF: &str = "explorer\nYou only read.\n\nFind calc.py and say where the bug is.";

fn brief() -> Value {
    json!({ "step_index": 0, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE",
        "content": format!("The following is a <SYSTEM_MESSAGE> not actually sent by the user.\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-03T17:48:03Z sender={SESSION} priority=MESSAGE_PRIORITY_HIGH content={BRIEF}\n</SYSTEM_MESSAGE>") })
}

/// A turn of the model's: what it wrote, and the tools it asked for, each as the notes keep
/// its arguments.
fn says(index: u64, content: Option<&str>, calls: Value) -> Value {
    let mut step = json!({ "step_index": index, "source": "MODEL", "type": "PLANNER_RESPONSE",
        "status": "DONE", "model": "gemini-4-hydrogen-high",
        "input_tokens": 2400, "cache_read_tokens": 8700, "output_tokens": 100 });
    if let Some(content) = content {
        step["content"] = content.into();
    }
    if calls.as_array().is_some_and(|calls| !calls.is_empty()) {
        step["tool_calls"] = calls;
    }
    step
}

fn result(index: u64, content: &str) -> Value {
    json!({ "step_index": index, "source": "MODEL", "type": "GENERIC", "status": "DONE",
        "content": format!("Created At: 2026-12-03T09:48:06-08:00\nCompleted At: 2026-12-03T09:48:07-08:00\nCreated At: 2026-12-03T09:48:06-08:00\nCompleted At: 2026-12-03T09:48:07-08:00\n{content}") })
}

fn report(index: u64, to: &str) -> Value {
    says(
        index,
        None,
        json!([{ "name": "send_message", "args": {
        "Message": "\"The bug is on line 2.\"", "Recipient": format!("\"{to}\"") } }]),
    )
}

fn reader() -> Reader {
    Reader::new("call-1".into(), CONVERSATION.into(), SESSION.into())
}

fn read(reader: &mut Reader, steps: &[Value]) -> Vec<Seen> {
    let mut seen = Vec::new();
    for step in steps {
        reader.step(step, &mut seen);
    }
    seen
}

/// What was seen, a line to each, without the counts that go with every turn.
fn told(seen: &[Seen]) -> Vec<String> {
    seen.iter()
        .filter_map(|seen| match seen {
            Seen::Found {
                worker,
                conversation,
            } => Some(format!("{worker} is {conversation}")),
            Seen::Done { worker } => Some(format!("{worker} done")),
            Seen::Resumed { worker } => Some(format!("{worker} resumed")),
            Seen::Event(AgentEvent::ToolCall {
                id,
                name,
                summary,
                parent,
                ..
            }) => Some(format!(
                "{} calls {name} ({summary}) as {id}",
                parent.as_deref().unwrap_or("nobody")
            )),
            Seen::Event(AgentEvent::ToolResult {
                id,
                output,
                is_error,
            }) => Some(format!("{id} came to {output:?}, failed: {is_error}")),
            Seen::Event(AgentEvent::Text {
                kind, text, parent, ..
            }) => Some(format!(
                "{} {kind:?}: {text}",
                parent.as_deref().unwrap_or("nobody")
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn a_sub_agents_steps_are_what_it_did_and_its_report_is_its_end() {
    let mut reader = reader();
    let seen = read(
        &mut reader,
        &[
            brief(),
            says(
                1,
                None,
                json!([
                    { "name": "read_file", "args": { "Path": "\"/work/calc.py\"" } },
                    { "name": "run_command", "args": { "CommandLine": "\"ls -la /work\"",
                        "WaitMsBeforeAsync": "5000", "toolSummary": "\"Check all files\"" } },
                ]),
            ),
            result(
                2,
                "Showing lines 1-2 of 2\n1: def add(a,b):\n2:     return a-b",
            ),
            result(
                3,
                "Command exited with code 2.\n\nCommand output:\nls: no such",
            ),
            report(4, SESSION),
            result(5, &format!("Message sent to \"{SESSION}\".")),
            says(6, Some("Report sent to parent agent."), json!([])),
        ],
    );
    assert_eq!(
        told(&seen),
        [
            "call-1 calls Read (File calc.py) as 8b4b230a-5173:1:0",
            "call-1 calls Run (ls -la /work) as 8b4b230a-5173:1:1",
            "8b4b230a-5173:1:0 came to \"Showing lines 1-2 of 2\\n1: def add(a,b):\\n2:     return a-b\", failed: false",
            "8b4b230a-5173:1:1 came to \"Command exited with code 2.\\n\\nCommand output:\\nls: no such\", failed: true",
            "call-1 Assistant: The bug is on line 2.",
            "call-1 Assistant: Report sent to parent agent.",
            "call-1 done",
        ]
    );
    // Arguments are read out of the strings the notes keep them in.
    let inputs: Vec<&Value> = seen
        .iter()
        .filter_map(|seen| match seen {
            Seen::Event(AgentEvent::ToolCall { input, .. }) => Some(input),
            _ => None,
        })
        .collect();
    assert_eq!(inputs[1]["CommandLine"], "ls -la /work");
    assert_eq!(inputs[1]["WaitMsBeforeAsync"], 5000);

    // The model it runs on is said once, and how far it has come with every turn.
    let progress: Vec<_> = seen
        .iter()
        .filter_map(|seen| match seen {
            Seen::Event(AgentEvent::SubagentProgress {
                id,
                activity,
                model,
                tokens,
                tool_uses,
            }) => Some((
                id.as_str(),
                activity.as_deref(),
                model.as_deref(),
                *tokens,
                *tool_uses,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        progress,
        [
            (
                "call-1",
                Some("ls -la /work"),
                Some("gemini-4-hydrogen-high"),
                Some(11200),
                Some(2)
            ),
            ("call-1", None, None, Some(11200), Some(2)),
            ("call-1", None, None, Some(11200), Some(2)),
        ]
    );
}

#[test]
fn a_sub_agent_that_waits_without_having_reported_is_still_at_work() {
    let mut reader = reader();
    let seen = read(
        &mut reader,
        &[
            brief(),
            says(
                1,
                None,
                json!([{ "name": "run_command", "args": { "CommandLine": "\"sleep 75\"" } }]),
            ),
            json!({ "step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "RUNNING",
                "content": "Created At: 2026-12-03T09:49:55-08:00\nTool is running as a background task with task id: x/task-2" }),
            // Nothing to call for while its command runs.
            says(3, Some("Launched `sleep 75`; waiting for it."), json!([])),
            json!({ "step_index": 4, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE",
                "content": "Task id \"x/task-2\" finished" }),
            // A report to someone else is not the end of its task either.
            report(5, "someone-else"),
            result(6, "Message sent."),
            says(7, Some("Told them."), json!([])),
        ],
    );
    assert!(
        !told(&seen).iter().any(|line| line.ends_with("done")),
        "{:?}",
        told(&seen)
    );

    // The model could not be reached: that is where it is, until the CLI gets through.
    let seen = read(
        &mut reader,
        &[
            json!({ "step_index": 8, "source": "SYSTEM", "type": "ERROR_MESSAGE", "status": "DONE",
            "error": "API error (attempt 1): transport error (ResourceExhausted, HTTP 429): You have exhausted your capacity on this model.\nmore" }),
        ],
    );
    assert!(matches!(
        &seen[..],
        [Seen::Event(AgentEvent::SubagentProgress { activity: Some(why), .. })]
            if why.starts_with("API error (attempt 1)") && !why.contains("more")
    ));
}

#[test]
fn a_sub_agent_written_back_to_is_at_work_again() {
    let mut reader = reader();
    let steps = [
        brief(),
        report(1, SESSION),
        result(2, "Message sent."),
        says(3, Some("Asked the architect."), json!([])),
    ];
    assert_eq!(
        told(&read(&mut reader, &steps)).last().unwrap(),
        "call-1 done"
    );
    // Steps it has had are not made anything of twice.
    assert!(read(&mut reader, &steps).is_empty());

    let seen = read(
        &mut reader,
        &[
            json!({ "step_index": 4, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "content": "Go on." }),
            says(
                5,
                None,
                json!([{ "name": "write_file", "args": { "Path": "\"/work/one.txt\"" } }]),
            ),
            // The answer to that call never came: the next turn is the end of it.
            report(6, SESSION),
            result(7, "Message sent."),
            says(8, None, json!([])),
        ],
    );
    assert_eq!(
        told(&seen),
        [
            "call-1 resumed",
            "call-1 calls Edit (File one.txt) as 8b4b230a-5173:5:0",
            "8b4b230a-5173:5:0 came to \"\", failed: false",
            "call-1 Assistant: The bug is on line 2.",
            "call-1 done",
        ]
    );
}

#[test]
fn the_notes_on_disk_are_followed_as_they_grow() {
    let notes = tempfile::tempdir().unwrap();
    let brain = notes.path().join("brain");
    let conversation = |name: &str| brain.join(name).join(".system_generated");
    let transcript = |name: &str| conversation(name).join("logs").join("transcript.jsonl");
    let write = |name: &str, steps: &[Value], cut: usize| {
        std::fs::create_dir_all(conversation(name).join("logs")).unwrap();
        let mut text: String = steps.iter().map(|step| format!("{step}\n")).collect();
        text.truncate(text.len() - cut);
        std::fs::write(transcript(name), text).unwrap();
    };
    let listed = conversation(SESSION).join("subagents");
    std::fs::create_dir_all(&listed).unwrap();

    let mut follower = Follower::new(Some(notes.path().to_owned()));
    let workers = vec![
        ("call-0".to_owned(), "implementer\n\nFix it.".to_owned()),
        ("call-1".to_owned(), BRIEF.to_owned()),
    ];
    // Nothing started yet, and a conversation that is no name is not looked for at all.
    assert!(follower.look(SESSION, &workers).is_empty());
    assert!(follower.look("../elsewhere", &workers).is_empty());

    // One sub-agent of an earlier run, which is nobody's, and one whose brief is a worker's.
    std::fs::write(listed.join("old-one.json"), "{}").unwrap();
    write(
        "old-one",
        &[json!({ "step_index": 0, "content": "content=Something else." })],
        0,
    );
    std::fs::write(listed.join(format!("{CONVERSATION}.json")), "{}").unwrap();
    let read_file = json!([{ "name": "read_file", "args": { "Path": "\"/work/calc.py\"" } }]);
    // Its second step is still being written.
    write(
        CONVERSATION,
        &[brief(), says(1, None, read_file.clone())],
        10,
    );
    assert_eq!(
        told(&follower.look(SESSION, &workers)),
        [format!("call-1 is {CONVERSATION}")]
    );

    write(
        CONVERSATION,
        &[
            brief(),
            says(1, None, read_file),
            result(2, "1: def add(a,b):"),
            report(3, SESSION),
        ],
        0,
    );
    // The other worker has still to be found; this one is not looked for again.
    let seen = follower.look(SESSION, &workers[..1]);
    assert_eq!(
        told(&seen),
        [
            "call-1 calls Read (File calc.py) as 8b4b230a-5173:1:0",
            "8b4b230a-5173:1:0 came to \"1: def add(a,b):\", failed: false",
            "call-1 Assistant: The bug is on line 2.",
        ]
    );
    assert!(follower.look(SESSION, &workers[..1]).is_empty());

    // Without knowing where the notes are, nothing is seen and nothing goes wrong.
    assert!(Follower::new(None).look(SESSION, &workers).is_empty());
}
