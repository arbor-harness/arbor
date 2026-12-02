//! Drives the Claude adapter against stand-in `claude` executables, to test the process
//! handling (spawning, stdin/stdout plumbing, shutdown) without the real CLI or a network.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use arbor_core::claude::ClaudeCode;
use arbor_core::event::{AgentEvent, TurnOutcome};
use arbor_core::{AgentHandle, AgentSpec, Provider, SpawnError};
use tempfile::TempDir;

/// Speaks just enough of the headless protocol for one turn that needs an approval.
const APPROVAL_TURN: &str = r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"type":"user"'*)
      echo '{"type":"system","subtype":"init","session_id":"s1","model":"fake","cwd":"/x","apiKeySource":"none"}'
      echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Write","input":{"file_path":"/x/a.txt","content":"hi"}}]}}'
      echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"/x/a.txt","content":"hi"},"tool_use_id":"t1"}}'
      ;;
    *'"behavior":"allow"'*)
      echo '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"written"}]}}'
      echo '{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"done"}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"usage":{"input_tokens":3,"output_tokens":2}}'
      ;;
    *'"behavior":"deny"'*)
      echo '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"denied","is_error":true}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"usage":{}}'
      ;;
  esac
done
"#;

/// Ignores both end-of-input and SIGTERM, and leaves a child process running.
const STUBBORN: &str = r#"#!/bin/sh
trap '' TERM
sleep 300 &
echo $! > "$0.child"
echo '{"type":"system","subtype":"init","session_id":"s1","apiKeySource":"none"}'
while :; do sleep 1; done
"#;

/// Starts an agent backed by `script`. The directory must outlive the agent.
fn start(script: &str) -> (TempDir, AgentHandle) {
    // Writing an executable and running it must not overlap with another test's fork, or the
    // exec can fail with "text file busy".
    static SPAWN: Mutex<()> = Mutex::new(());
    let _guard = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("claude");
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let claude = ClaudeCode {
        binary,
        ..ClaudeCode::default()
    };
    let handle = claude.spawn(&AgentSpec::new(dir.path())).unwrap();
    (dir, handle)
}

async fn next(agent: &mut AgentHandle) -> AgentEvent {
    tokio::time::timeout(Duration::from_secs(10), agent.next_event())
        .await
        .expect("the agent went quiet")
        .expect("the agent's events ended early")
}

/// Events up to and including the first one matching `stop`.
async fn until(agent: &mut AgentHandle, stop: impl Fn(&AgentEvent) -> bool) -> Vec<AgentEvent> {
    let mut seen = Vec::new();
    loop {
        let event = next(agent).await;
        let done = stop(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// Whether `pid` is a live process. A zombie awaiting its parent counts as gone.
fn is_running(pid: &str) -> bool {
    let ps = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&ps.stdout);
    ps.status.success() && !state.trim().is_empty() && !state.trim().starts_with('Z')
}

async fn read_when_written(path: &Path) -> String {
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.trim().is_empty()
        {
            return text.trim().to_owned();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{} was never written", path.display());
}

#[tokio::test]
async fn a_turn_runs_through_an_approval_to_completion() {
    let (_dir, mut agent) = start(APPROVAL_TURN);
    let control = agent.controller();

    control.prompt("write the file");
    let events = until(&mut agent, |e| {
        matches!(e, AgentEvent::PermissionRequest(_))
    })
    .await;
    assert_eq!(events[0], AgentEvent::TurnStarted);
    assert!(matches!(events[1], AgentEvent::SessionStarted(_)));
    assert!(matches!(&events[2], AgentEvent::ToolCall { name, .. } if name == "Write"));
    let AgentEvent::PermissionRequest(request) = &events[3] else {
        unreachable!()
    };
    assert_eq!(request.summary, "a.txt");

    control.permission(&request.id, true);
    let events = until(&mut agent, |e| matches!(e, AgentEvent::TurnFinished(_))).await;
    assert!(matches!(
        &events[0],
        AgentEvent::ToolResult { output, is_error: false, .. } if output == "written"
    ));
    assert!(matches!(&events[1], AgentEvent::Text { text, .. } if text == "done"));
    let AgentEvent::TurnFinished(summary) = &events[2] else {
        unreachable!()
    };
    assert_eq!(summary.outcome, TurnOutcome::Completed);
    assert_eq!((summary.input_tokens, summary.output_tokens), (3, 2));

    control.shutdown();
    assert_eq!(next(&mut agent).await, AgentEvent::Exited { code: Some(0) });
    assert_eq!(agent.next_event().await, None);
}

#[tokio::test]
async fn a_denied_approval_reaches_the_cli() {
    let (_dir, mut agent) = start(APPROVAL_TURN);
    let control = agent.controller();

    control.prompt("write the file");
    let events = until(&mut agent, |e| {
        matches!(e, AgentEvent::PermissionRequest(_))
    })
    .await;
    let Some(AgentEvent::PermissionRequest(request)) = events.last() else {
        unreachable!()
    };
    control.permission(&request.id, false);

    let events = until(&mut agent, |e| matches!(e, AgentEvent::TurnFinished(_))).await;
    assert!(matches!(
        &events[0],
        AgentEvent::ToolResult { is_error: true, .. }
    ));
}

#[tokio::test]
async fn dropping_the_handle_stops_the_agent() {
    let (dir, mut agent) = start(STUBBORN);
    until(&mut agent, |e| matches!(e, AgentEvent::SessionStarted(_))).await;
    let child = read_when_written(&dir.path().join("claude.child")).await;
    assert!(is_running(&child));

    drop(agent);
    for _ in 0..100 {
        if !is_running(&child) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the agent's child process outlived its handle");
}

#[tokio::test]
async fn a_cli_that_will_not_exit_is_killed_along_with_its_children() {
    let (dir, mut agent) = start(STUBBORN);
    until(&mut agent, |e| matches!(e, AgentEvent::SessionStarted(_))).await;
    let child = read_when_written(&dir.path().join("claude.child")).await;
    assert!(is_running(&child));

    agent.controller().shutdown();
    // Killed by a signal, so there is no exit code.
    assert_eq!(next(&mut agent).await, AgentEvent::Exited { code: None });
    assert!(!is_running(&child), "the agent's child process survived");
}

#[tokio::test]
async fn a_missing_cli_is_reported_with_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let claude = ClaudeCode {
        binary: dir.path().join("no-such-claude"),
        ..ClaudeCode::default()
    };
    let error = claude.spawn(&AgentSpec::new(dir.path())).unwrap_err();
    assert!(matches!(error, SpawnError::NotFound { .. }), "{error:?}");
    assert!(error.to_string().contains("Install the Claude Code CLI"));

    let error = ClaudeCode::default()
        .spawn(&AgentSpec::new(dir.path().join("missing")))
        .unwrap_err();
    assert!(matches!(error, SpawnError::BadCwd(_)), "{error:?}");
}
