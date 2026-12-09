//! Drives the Claude adapter against stand-in `claude` executables, to test the process
//! handling (spawning, stdin/stdout plumbing, shutdown) without the real CLI or a network.
#![cfg(unix)]

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use tokio::time::timeout;

use arbor_core::claude::ClaudeCode;
use arbor_core::event::{AgentEvent, TurnOutcome};
use arbor_core::{
    AgentHandle, AgentSpec, Provider, ProviderStatus, SpawnError, ToolServer, Transport,
};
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

/// Answers what the application asks a CLI about itself: its version, who is signed in (from
/// `FAKE_STATUS`), and, started as an agent would be, which models it offers.
const DESCRIBES: &str = r#"#!/bin/sh
case "$1" in
  --version) echo "9.9.9 (Claude Code)"; exit 0 ;;
  auth) echo "$FAKE_STATUS"; exit 0 ;;
esac
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*)
      echo '{"type":"system","subtype":"hook_started"}'
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"arbor-describe","response":{"models":[{"value":"default","resolvedModel":"claude-big-9","displayName":"Default (recommended)","description":"Big 9","supportsEffort":true,"supportedEffortLevels":["low","high","max"]},{"value":"small","resolvedModel":"claude-small-9","displayName":"Small","description":"Small 9","supportsEffort":false}]}}}'
      ;;
  esac
done
"#;

/// Switches between models as asked and says what effort it would run each at: "big" at
/// medium, "small" at none, and "gone" it does not have.
const EFFORTS: &str = r#"#!/bin/sh
model=default
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
  case "$line" in
    *'"subtype":"set_model"'*)
      model=$(printf '%s' "$line" | sed 's/.*"model":"\([^"]*\)".*/\1/')
      if [ "$model" = gone ]; then
        echo '{"type":"control_response","response":{"subtype":"error","request_id":"'"$id"'","error":"no such model"}}'
      else
        echo '{"type":"system","subtype":"status"}'
        echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$id"'","response":{}}}'
      fi
      ;;
    *'"subtype":"get_settings"'*)
      case "$model" in
        big) effort='"medium"' ;;
        *) effort=null ;;
      esac
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$id"'","response":{"applied":{"model":"'"$model"'","effort":'"$effort"'}}}}'
      ;;
  esac
done
"#;

/// A CLI from before it could say who is signed in or what it offers.
const OLD: &str = r#"#!/bin/sh
case "$1" in
  --version) echo "1.0.0 (Claude Code)"; exit 0 ;;
esac
echo "error: unknown command" >&2
exit 1
"#;

// Describing a CLI starts its processes as it goes, so the guard is held until it is done:
// each test has a thread of its own, and this is the only thing waiting on it.
#[allow(clippy::await_holding_lock)]
async fn describe(script: &str, status: &str) -> arbor_core::ProviderInfo {
    let _guard = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("claude");
    write_executable(&binary, script);
    let claude = ClaudeCode {
        binary,
        env: vec![("FAKE_STATUS".to_owned(), status.to_owned())],
        ..ClaudeCode::default()
    };
    claude.describe().await
}

/// Has a child write the stand-in. Were this process to hold the file open for writing, a fork
/// made by another test at that moment would carry the open file along, and running the
/// stand-in would fail with "text file busy".
fn write_executable(path: &std::path::Path, script: &str) {
    let written = std::process::Command::new("sh")
        .args(["-c", r#"printf %s "$2" > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .arg(script)
        .status()
        .unwrap();
    assert!(written.success());
}

/// Writing an executable and running it must not overlap with another test's fork, or the exec
/// can fail with "text file busy".
static SPAWN: Mutex<()> = Mutex::new(());

/// Starts an agent backed by `script`. The directory must outlive the agent.
fn start(script: &str) -> (TempDir, AgentHandle) {
    let _guard = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("claude");
    write_executable(&binary, script);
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

#[tokio::test]
async fn describing_reports_who_is_signed_in_and_the_models_on_offer() {
    let status = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"ada@example.com","subscriptionType":"max"}"#;
    let info = describe(DESCRIBES, status).await;
    assert_eq!(info.status, ProviderStatus::Ready, "{:?}", info.problem);
    assert_eq!(info.version.as_deref(), Some("9.9.9"));
    assert_eq!(info.account.as_deref(), Some("ada@example.com · Max plan"));
    assert!(!info.needs_sign_in);
    let models: Vec<(&str, Option<&str>, usize)> = info
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.resolved.as_deref(), m.efforts.len()))
        .collect();
    assert_eq!(
        models,
        [
            ("default", Some("claude-big-9"), 3),
            ("small", Some("claude-small-9"), 0)
        ]
    );
}

#[tokio::test]
async fn the_effort_each_model_runs_at_by_default_is_asked_of_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let claude = {
        let _guard = SPAWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let binary = dir.path().join("claude");
        write_executable(&binary, EFFORTS);
        ClaudeCode {
            binary,
            ..ClaudeCode::default()
        }
    };
    let models = ["big", "gone", "small"].map(str::to_owned).to_vec();
    let asking = claude.usual_efforts(models).expect("Claude Code can say");
    let efforts = timeout(Duration::from_secs(10), asking).await.unwrap();
    assert_eq!(
        efforts,
        [
            ("big".to_owned(), Some("medium".to_owned())),
            ("small".to_owned(), None)
        ],
        "a model it does not have is left out"
    );
}

#[tokio::test]
async fn a_cli_that_is_not_signed_in_is_not_called_ready() {
    let info = describe(DESCRIBES, r#"{"loggedIn":false,"authMethod":"none"}"#).await;
    assert_eq!(info.status, ProviderStatus::Unavailable);
    assert!(info.needs_sign_in, "which signing in would fix");
    assert!(info.problem.unwrap().contains("not signed in"));
    assert_eq!(info.models.len(), 2, "what it offers is still known");
}

#[tokio::test]
async fn an_older_cli_is_taken_at_its_word() {
    // It cannot say who is signed in or what it has, so it gets the usual names and a try.
    let info = describe(OLD, "").await;
    assert_eq!(info.status, ProviderStatus::Ready, "{:?}", info.problem);
    assert_eq!(info.version.as_deref(), Some("1.0.0"));
    assert_eq!(info.account, None);
    let models: Vec<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(models, ["opus", "sonnet", "haiku"]);
}

#[tokio::test]
async fn signing_in_runs_the_clis_own_sign_in() {
    let sign_in = ClaudeCode::default().sign_in().expect("it has one");
    let args: Vec<_> = sign_in
        .command
        .as_std()
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args, ["auth", "login"]);
    assert!(sign_in.accepts_code);
}

/// Keeps what it was started with for the test to read, and says of its tool servers that
/// one is still being reached the first time it is asked, and reached the second.
const TRIES_SERVERS: &str = r#"#!/bin/sh
printf '%s\n' "$*" > "$0.args"
env > "$0.env"
prev=
for arg in "$@"; do
  if [ "$prev" = --mcp-config ]; then printf '%s' "$arg" > "$0.told"; cp "$arg" "$0.config"; fi
  prev=$arg
done
asked=0
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"mcp_status"'*)
      id=${line#*\"request_id\":\"}; id=${id%%\"*}
      asked=$((asked + 1))
      if [ "$asked" -lt 2 ]; then status=pending; else status=connected; fi
      echo "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"$id\",\"response\":{\"mcpServers\":[{\"name\":\"linear\",\"status\":\"$status\",\"tools\":[{\"name\":\"list_issues\"},{\"name\":\"create_issue\"}]},{\"name\":\"notes\",\"status\":\"failed\",\"error\":\"ENOENT: no such file or directory, posix_spawn\"}]}}}"
      ;;
  esac
done
"#;

fn servers() -> Vec<ToolServer> {
    vec![
        ToolServer {
            name: "linear".into(),
            transport: Transport::Http {
                url: "https://mcp.example.com/s/k3y-in-the-address/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer h3ader-key".into())],
            },
            trusted: false,
            call_timeout_secs: 150,
        },
        ToolServer {
            name: "notes".into(),
            transport: Transport::Command {
                program: "no-such-notes-server".into(),
                args: vec!["--root".into(), "/home/me/notes".into()],
                env: vec![("NOTES_KEY".into(), "env-k3y".into())],
            },
            trusted: true,
            call_timeout_secs: 150,
        },
    ]
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn trying_servers_says_what_the_cli_made_of_each_and_keeps_their_keys_out_of_sight() {
    let _guard = SPAWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("claude");
    write_executable(&binary, TRIES_SERVERS);
    let claude = ClaudeCode {
        binary: binary.clone(),
        ..ClaudeCode::default()
    };
    let trying = claude.check_servers(&servers(), dir.path()).unwrap();
    let reports = timeout(Duration::from_secs(20), trying).await.unwrap();

    // It was asked again until the one still being reached had been.
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].name, "linear");
    assert_eq!(reports[0].problem, None);
    assert_eq!(reports[0].tools, ["list_issues", "create_issue"]);
    assert_eq!(reports[1].name, "notes");
    assert!(reports[1].tools.is_empty());
    assert_eq!(
        reports[1].problem.as_deref(),
        Some("Its command was not found on this computer.")
    );

    // What the servers are given was in a file only this user could read, and nowhere that
    // another user, or anything the CLI starts, could see it.
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    let (args, env) = (read("claude.args"), read("claude.env"));
    for hidden in ["k3y-in-the-address", "h3ader-key", "env-k3y"] {
        assert!(
            !args.contains(hidden),
            "{hidden} on the command line: {args}"
        );
        assert!(!env.contains(hidden), "{hidden} in the environment");
    }
    assert!(args.contains("--strict-mcp-config"), "{args}");
    let config: serde_json::Value = serde_json::from_str(&read("claude.config")).unwrap();
    assert_eq!(
        config["mcpServers"]["linear"]["headers"]["Authorization"],
        "Bearer h3ader-key"
    );
    assert_eq!(config["mcpServers"]["notes"]["env"]["NOTES_KEY"], "env-k3y");
    // The file is gone once the CLI has.
    assert!(!Path::new(&read("claude.told")).exists());
}
