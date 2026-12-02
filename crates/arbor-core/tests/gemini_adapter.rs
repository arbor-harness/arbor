//! Drives the Gemini adapter against a stand-in `agy` executable, to test the process handling
//! (spawning, the handshake, stdin/stdout plumbing, shutdown) without the real CLI or a network.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;
use std::time::Duration;

use arbor_core::event::{AgentEvent, Auth, TurnOutcome};
use arbor_core::gemini::Gemini;
use arbor_core::{AgentHandle, AgentSpec, Provider, ProviderStatus, SpawnError};
use tempfile::TempDir;

/// Speaks just enough of the Agent Client Protocol to open a session and run one turn that
/// needs an approval, and lists models the way `agy models` does. Nobody is signed in when
/// `FAKE_SIGNED_OUT` is set.
const AGY: &str = r#"#!/bin/sh
if [ "$1" = models ]; then
  echo "Fetching available models..."
  echo "gemini-4-neon-high     Gemini 4 Neon (High)"
  echo "gemini-4-neon-medium   Gemini 4 Neon (Medium)"
  echo "gemini-4-hydrogen-low  Gemini 4 Hydrogen (Low)"
  exit 0
fi
[ "$1" = acp ] || { echo "expected acp, got: $*" >&2; exit 64; }
refuse() { echo "{\"jsonrpc\":\"2.0\",\"error\":{\"code\":-32000,\"message\":\"Authentication required\"},\"id\":$1}"; }
while IFS= read -r line; do
  id=${line#*\"id\":}; id=${id%%,*}
  case "$line" in
    *'"method":"initialize"'*)
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"sessionCapabilities\":{\"resume\":{}}},\"agentInfo\":{\"name\":\"Antigravity ACP Server\",\"version\":\"9.9.9\"}}}" ;;
    *'"method":"session/list"'*)
      if [ -n "$FAKE_SIGNED_OUT" ]; then refuse "$id"; else echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessions\":[]}}"; fi ;;
    *'"method":"session/new"'*)
      if [ -n "$FAKE_SIGNED_OUT" ]; then refuse "$id"; else echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"s1\",\"models\":{\"currentModelId\":\"gemini-4-neon-medium\",\"availableModels\":[]}}}"; fi ;;
    *'"method":"session/prompt"'*)
      prompt=$id
      echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"ls","kind":"execute","status":"pending","rawInput":{"command":"ls"}}}}'
      echo '{"jsonrpc":"2.0","id":0,"method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":"t1","title":"ls","kind":"execute"},"options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}}'
      ;;
    *'"optionId":"yes"'*)
      echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"a.txt"}}]}}}'
      echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}}}}'
      echo "{\"jsonrpc\":\"2.0\",\"id\":$prompt,\"result\":{\"stopReason\":\"end_turn\",\"usage\":{\"inputTokens\":3,\"outputTokens\":2}}}"
      ;;
    *'"optionId":"no"'*)
      echo '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"failed"}}}'
      echo "{\"jsonrpc\":\"2.0\",\"id\":$prompt,\"result\":{\"stopReason\":\"end_turn\"}}"
      ;;
  esac
done
"#;

/// Greets, complains, and dies.
const DIES: &str = r#"#!/bin/sh
IFS= read -r line
printf '\033[31mERROR\033[0m the disk is full\n' >&2
exit 3
"#;

/// An `agy` backed by `script`. The directory must outlive whatever is started from it.
fn stand_in(script: &str) -> (TempDir, Gemini) {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("agy");
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let gemini = Gemini {
        binary,
        ..Gemini::default()
    };
    (dir, gemini)
}

/// Writing an executable and running it must not overlap with another test's fork, or the exec
/// can fail with "text file busy".
static SPAWN: Mutex<()> = Mutex::new(());

fn start(script: &str, signed_out: bool) -> (TempDir, AgentHandle) {
    let _guard = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (dir, mut gemini) = stand_in(script);
    if signed_out {
        gemini.env = vec![("FAKE_SIGNED_OUT".to_owned(), "1".to_owned())];
    }
    let handle = gemini.spawn(&AgentSpec::new(dir.path())).unwrap();
    (dir, handle)
}

async fn describe(signed_out: bool) -> arbor_core::ProviderInfo {
    let (dir, gemini) = {
        let _guard = SPAWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (dir, mut gemini) = stand_in(AGY);
        if signed_out {
            gemini.env = vec![("FAKE_SIGNED_OUT".to_owned(), "1".to_owned())];
        }
        (dir, gemini)
    };
    // The models are asked for once the sign-in is known, so the file stays put throughout.
    let info = gemini.describe().await;
    drop(dir);
    info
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

#[tokio::test]
async fn a_turn_runs_through_an_approval_to_completion() {
    let (_dir, mut agent) = start(AGY, false);
    let control = agent.controller();

    control.prompt("list the files");
    let events = until(&mut agent, |e| {
        matches!(e, AgentEvent::PermissionRequest(_))
    })
    .await;
    assert_eq!(events[0], AgentEvent::TurnStarted);
    let AgentEvent::SessionStarted(info) = &events[1] else {
        panic!("{events:?}");
    };
    assert_eq!(info.session_id, "s1");
    assert_eq!(info.model.as_deref(), Some("gemini-4-neon-medium"));
    assert_eq!(info.auth, Auth::Login);
    assert_eq!(info.provider_version.as_deref(), Some("9.9.9"));
    assert!(
        matches!(&events[2], AgentEvent::ToolCall { name, summary, .. }
        if name == "Run" && summary == "ls")
    );
    let Some(AgentEvent::PermissionRequest(request)) = events.last() else {
        unreachable!()
    };
    assert_eq!(request.tool_call_id.as_deref(), Some("t1"));

    control.permission(&request.id, true);
    let events = until(&mut agent, |e| matches!(e, AgentEvent::TurnFinished(_))).await;
    assert!(matches!(
        &events[0],
        AgentEvent::ToolResult { output, is_error: false, .. } if output == "a.txt"
    ));
    assert!(matches!(&events[1], AgentEvent::TextDelta { text, .. } if text == "done"));
    let Some(AgentEvent::TurnFinished(summary)) = events.last() else {
        unreachable!()
    };
    assert_eq!(summary.outcome, TurnOutcome::Completed);
    assert_eq!((summary.input_tokens, summary.output_tokens), (3, 2));

    // End of input is all it takes for the CLI to go.
    control.shutdown();
    assert_eq!(next(&mut agent).await, AgentEvent::Exited { code: Some(0) });
    assert_eq!(agent.next_event().await, None);
}

#[tokio::test]
async fn a_denied_approval_reaches_the_cli() {
    let (_dir, mut agent) = start(AGY, false);
    let control = agent.controller();

    control.prompt("list the files");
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
async fn a_turn_with_nobody_signed_in_fails_saying_so_and_the_cli_is_stopped() {
    let (_dir, mut agent) = start(AGY, true);
    agent.controller().prompt("hello");
    let events = until(&mut agent, |e| matches!(e, AgentEvent::Exited { .. })).await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::TurnFinished(turn)
            if matches!(&turn.outcome, TurnOutcome::Failed(why) if why.contains("not signed in"))
    )));
    // Stopping it was this side's doing, so it is not said to have stopped by itself.
    assert!(!events.iter().any(
        |event| matches!(event, AgentEvent::Notice { text, .. } if text.contains("by itself"))
    ));
}

#[tokio::test]
async fn a_cli_that_dies_leaves_its_last_words() {
    let (_dir, mut agent) = start(DIES, false);
    let events = until(&mut agent, |e| matches!(e, AgentEvent::Exited { .. })).await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Notice { text, .. } if text == "Gemini stopped by itself.\nERROR the disk is full"
    )));
    assert_eq!(events.last(), Some(&AgentEvent::Exited { code: Some(3) }));
}

#[tokio::test]
async fn a_missing_cli_is_reported_with_what_to_do() {
    let gemini = Gemini {
        binary: "/nonexistent/agy".into(),
        ..Gemini::default()
    };
    let error = gemini
        .spawn(&AgentSpec::new(std::env::temp_dir()))
        .unwrap_err();
    assert!(matches!(error, SpawnError::NotFound { .. }), "{error:?}");

    let info = gemini.describe().await;
    assert_eq!(info.status, ProviderStatus::Unavailable);
    assert!(info.problem.unwrap().contains("antigravity.google"));
    assert!(!info.needs_sign_in);
}

#[tokio::test]
async fn describing_reports_the_sign_in_and_the_models() {
    let info = describe(false).await;
    assert_eq!(
        (info.id.as_str(), info.label.as_str()),
        ("gemini", "Gemini")
    );
    assert_eq!(info.status, ProviderStatus::Ready, "{:?}", info.problem);
    assert_eq!(info.version.as_deref(), Some("9.9.9"));
    let models: Vec<(&str, &str, Vec<&str>)> = info
        .models
        .iter()
        .map(|m| {
            (
                m.id.as_str(),
                m.label.as_str(),
                m.efforts.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        models,
        [
            ("gemini-4-neon", "Gemini 4 Neon", vec!["medium", "high"]),
            ("gemini-4-hydrogen", "Gemini 4 Hydrogen", vec!["low"]),
        ]
    );
    assert!(!info.needs_sign_in);

    let signed_out = describe(true).await;
    assert_eq!(signed_out.status, ProviderStatus::Unavailable);
    assert!(signed_out.problem.unwrap().contains("not signed in"));
    assert!(signed_out.needs_sign_in, "which signing in would fix");
    assert!(signed_out.models.is_empty());
}
