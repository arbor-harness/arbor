//! Drives the Codex adapter against stand-in `codex` executables, to test the process handling
//! (spawning, the handshake, stdin/stdout plumbing, shutdown) without the real CLI or a network.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use arbor_core::codex::Codex;
use arbor_core::event::{AgentEvent, Auth, NoticeLevel, TurnOutcome};
use arbor_core::{AgentHandle, AgentSpec, Provider, ProviderStatus, SpawnError};
use tempfile::TempDir;

/// Speaks just enough of the app server's protocol to open a conversation and run one turn
/// that needs an approval. Who is logged in comes from `FAKE_ACCOUNT`.
const APP_SERVER: &str = r#"#!/bin/sh
[ "$1" = app-server ] || { echo "expected app-server, got: $*" >&2; exit 64; }
account=${FAKE_ACCOUNT:-'{"type":"chatgpt","email":null,"planType":"plus"}'}
done_turn() {
  echo '{"method":"thread/tokenUsage/updated","params":{"threadId":"th1","turnId":"tu1","tokenUsage":{"total":{"inputTokens":3,"outputTokens":2,"totalTokens":5}}}}'
  echo '{"method":"turn/completed","params":{"threadId":"th1","turn":{"id":"tu1","status":"completed","durationMs":5,"error":null}}}'
}
while IFS= read -r line; do
  id=${line#*\"id\":}; id=${id%%,*}
  case "$line" in
    *'"method":"initialize"'*)
      echo "{\"id\":$id,\"result\":{\"userAgent\":\"arbor/9.9.9 (test)\"}}" ;;
    *'"method":"account/read"'*)
      echo "{\"id\":$id,\"result\":{\"account\":$account,\"requiresOpenaiAuth\":true}}" ;;
    *'"method":"model/list"'*)
      echo "{\"id\":$id,\"result\":{\"data\":[{\"id\":\"gpt-big\",\"displayName\":\"GPT Big\",\"description\":\"Most capable.\",\"hidden\":false,\"isDefault\":true,\"multiAgentVersion\":\"v2\",\"supportedReasoningEfforts\":[{\"reasoningEffort\":\"low\",\"description\":\"Quick\"},{\"reasoningEffort\":\"high\",\"description\":\"Thorough\"}],\"defaultReasoningEffort\":\"low\"},{\"id\":\"gpt-old\",\"displayName\":\"GPT Old\",\"description\":\"Legacy.\",\"hidden\":false,\"isDefault\":false,\"multiAgentVersion\":\"v1\"},{\"id\":\"gpt-internal\",\"displayName\":\"Internal\",\"description\":\"\",\"hidden\":true,\"isDefault\":false}],\"nextCursor\":null}}" ;;
    *'"method":"thread/start"'*)
      echo "{\"id\":$id,\"result\":{\"thread\":{\"id\":\"th1\"},\"model\":\"gpt-big\",\"cwd\":\"/x\"}}" ;;
    *'"method":"turn/start"'*)
      echo "{\"id\":$id,\"result\":{\"turn\":{\"id\":\"tu1\"}}}"
      echo '{"method":"turn/started","params":{"threadId":"th1","turn":{"id":"tu1"}}}'
      echo '{"method":"item/started","params":{"threadId":"th1","turnId":"tu1","item":{"type":"commandExecution","id":"c1","command":"/bin/bash -lc ls","cwd":"/x","status":"inProgress"}}}'
      echo '{"id":0,"method":"item/commandExecution/requestApproval","params":{"threadId":"th1","turnId":"tu1","itemId":"c1","command":"/bin/bash -lc ls","cwd":"/x"}}'
      ;;
    *'"decision":"accept"'*)
      # printf, because some shells' echo would turn the \n into a line break.
      printf '%s\n' '{"method":"item/completed","params":{"threadId":"th1","turnId":"tu1","item":{"type":"commandExecution","id":"c1","command":"/bin/bash -lc ls","status":"completed","exitCode":0,"aggregatedOutput":"a.txt\n"}}}'
      echo '{"method":"item/completed","params":{"threadId":"th1","turnId":"tu1","item":{"type":"agentMessage","id":"m1","text":"done"}}}'
      done_turn
      ;;
    *'"decision":"decline"'*)
      echo '{"method":"item/completed","params":{"threadId":"th1","turnId":"tu1","item":{"type":"commandExecution","id":"c1","command":"/bin/bash -lc ls","status":"declined","exitCode":null,"aggregatedOutput":null}}}'
      done_turn
      ;;
  esac
done
"#;

/// Greets, complains, and dies.
const DIES: &str = r#"#!/bin/sh
IFS= read -r line
echo '{"id":1,"result":{"userAgent":"arbor/9.9.9 (test)"}}'
printf '\033[31mERROR\033[0m the disk is full\n' >&2
exit 3
"#;

/// Ignores both end-of-input and SIGTERM, and leaves a child process running.
const STUBBORN: &str = r#"#!/bin/sh
trap '' TERM
sleep 300 &
echo $! > "$0.child"
while :; do sleep 1; done
"#;

/// A `codex` backed by `script`. The directory must outlive whatever is started from it.
fn stand_in(script: &str) -> (TempDir, Codex) {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("codex");
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let codex = Codex {
        binary,
        ..Codex::default()
    };
    (dir, codex)
}

/// Writing an executable and running it must not overlap with another test's fork, or the exec
/// can fail with "text file busy".
static SPAWN: Mutex<()> = Mutex::new(());

fn start(script: &str) -> (TempDir, AgentHandle) {
    let _guard = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (dir, codex) = stand_in(script);
    let handle = codex.spawn(&AgentSpec::new(dir.path())).unwrap();
    (dir, handle)
}

#[allow(clippy::await_holding_lock)]
async fn describe(
    script: &str,
    account: Option<&str>,
    subscription_only: bool,
) -> arbor_core::ProviderInfo {
    // Describing starts the process as it goes, so the guard is held until it is done: each
    // test has a thread of its own, and this is the only thing waiting on it.
    let _guard = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (_dir, mut codex) = stand_in(script);
    codex.subscription_only = subscription_only;
    codex.env = account
        .map(|account| ("FAKE_ACCOUNT".to_owned(), account.to_owned()))
        .into_iter()
        .collect();
    codex.describe().await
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
    let (_dir, mut agent) = start(APP_SERVER);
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
    assert_eq!(info.session_id, "th1");
    assert_eq!(info.auth, Auth::Login);
    assert_eq!(info.provider_version.as_deref(), Some("9.9.9"));
    assert!(
        matches!(&events[2], AgentEvent::ToolCall { name, summary, .. }
        if name == "Shell" && summary == "ls")
    );
    let Some(AgentEvent::PermissionRequest(request)) = events.last() else {
        unreachable!()
    };
    assert_eq!(request.summary, "ls");

    control.permission(&request.id, true);
    let events = until(&mut agent, |e| matches!(e, AgentEvent::TurnFinished(_))).await;
    assert!(matches!(
        &events[0],
        AgentEvent::ToolResult { output, is_error: false, .. } if output == "a.txt\n"
    ));
    assert!(matches!(&events[1], AgentEvent::Text { text, .. } if text == "done"));
    let Some(AgentEvent::TurnFinished(summary)) = events.last() else {
        unreachable!()
    };
    assert_eq!(summary.outcome, TurnOutcome::Completed);
    assert_eq!((summary.input_tokens, summary.output_tokens), (3, 2));

    // End of input is all it takes for the server to go.
    control.shutdown();
    assert_eq!(next(&mut agent).await, AgentEvent::Exited { code: Some(0) });
    assert_eq!(agent.next_event().await, None);
}

#[tokio::test]
async fn a_denied_approval_reaches_the_cli() {
    let (_dir, mut agent) = start(APP_SERVER);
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
        AgentEvent::ToolResult { is_error: true, output, .. } if output.contains("not allowed")
    ));
}

#[tokio::test]
async fn a_cli_that_dies_leaves_its_last_words() {
    let (_dir, mut agent) = start(DIES);
    let events = until(&mut agent, |e| matches!(e, AgentEvent::Exited { .. })).await;
    let [
        AgentEvent::Notice { level, text },
        AgentEvent::Exited { code },
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(*level, NoticeLevel::Error);
    // Without the colour codes it was printed with.
    assert_eq!(text, "Codex stopped by itself.\nERROR the disk is full");
    assert_eq!(*code, Some(3));
}

#[tokio::test]
async fn a_cli_that_will_not_exit_is_killed_along_with_its_children() {
    let (dir, mut agent) = start(STUBBORN);
    let child = read_when_written(&dir.path().join("codex.child")).await;
    assert!(is_running(&child));

    agent.controller().shutdown();
    // Killed by a signal, so there is no exit code. Stopping was asked for, so it is not
    // reported as the CLI going away by itself.
    assert_eq!(next(&mut agent).await, AgentEvent::Exited { code: None });
    assert!(!is_running(&child), "the agent's child process survived");
}

#[tokio::test]
async fn dropping_the_handle_stops_the_agent() {
    let (dir, agent) = start(STUBBORN);
    let child = read_when_written(&dir.path().join("codex.child")).await;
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
async fn a_missing_cli_is_reported_with_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let codex = Codex {
        binary: dir.path().join("no-such-codex"),
        ..Codex::default()
    };
    let error = codex.spawn(&AgentSpec::new(dir.path())).unwrap_err();
    assert!(matches!(error, SpawnError::NotFound { .. }), "{error:?}");
    assert!(error.to_string().contains("Install the Codex CLI"));

    let info = codex.describe().await;
    assert_eq!(info.status, ProviderStatus::Unavailable);
    assert!(info.problem.unwrap().contains("was not found"));

    let error = Codex::default()
        .spawn(&AgentSpec::new(dir.path().join("missing")))
        .unwrap_err();
    assert!(matches!(error, SpawnError::BadCwd(_)), "{error:?}");
}

#[tokio::test]
async fn describing_reports_the_login_and_the_models() {
    let info = describe(APP_SERVER, None, true).await;
    assert_eq!(info.id, "codex");
    assert_eq!(info.label, "Codex");
    assert_eq!(info.status, ProviderStatus::Ready, "{:?}", info.problem);
    assert_eq!(info.account.as_deref(), Some("ChatGPT Plus subscription"));
    assert_eq!(info.version.as_deref(), Some("9.9.9"));
    // Models the CLI hides from its own picker are not offered here either.
    let models: Vec<(&str, &str, bool, bool)> = info
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.label.as_str(), m.default, m.delegates))
        .collect();
    assert_eq!(
        models,
        [
            ("gpt-big", "GPT Big", true, true),
            // An older model, which Codex gives no way to start sub-agents.
            ("gpt-old", "GPT Old", false, false),
        ]
    );
    assert_eq!(info.models[0].note.as_deref(), Some("Most capable."));
    // The effort levels each model can be asked for come from the CLI too.
    assert_eq!(info.models[0].efforts, ["low", "high"]);
    assert_eq!(info.models[0].default_effort.as_deref(), Some("low"));
    assert!(info.models[1].efforts.is_empty());
    assert!(!info.needs_sign_in);
}

#[tokio::test]
async fn describing_says_when_work_would_not_go_to_a_subscription() {
    let not_logged_in = describe(APP_SERVER, Some("null"), true).await;
    assert_eq!(not_logged_in.status, ProviderStatus::Unavailable);
    assert!(not_logged_in.problem.unwrap().contains("not signed in"));
    assert!(not_logged_in.needs_sign_in, "which signing in would fix");
    assert_eq!(
        not_logged_in.models.len(),
        2,
        "what it offers is still known"
    );

    let api_key = describe(APP_SERVER, Some(r#"{"type":"apiKey"}"#), true).await;
    assert_eq!(api_key.status, ProviderStatus::Unavailable);
    assert!(api_key.problem.unwrap().contains("billed per token"));

    // Unless the person said that being billed per token is fine.
    let allowed = describe(APP_SERVER, Some(r#"{"type":"apiKey"}"#), false).await;
    assert_eq!(allowed.status, ProviderStatus::Ready);
    assert_eq!(
        allowed.account.as_deref(),
        Some("OpenAI API key, billed per token")
    );
}

#[tokio::test]
async fn describing_a_cli_that_does_not_answer_gives_up() {
    let info = describe(DIES, None, true).await;
    assert_eq!(info.status, ProviderStatus::Unavailable);
    assert!(info.problem.unwrap().contains("did not answer"));
}
