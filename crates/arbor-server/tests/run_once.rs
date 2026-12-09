//! Runs `arbor-server run` against stand-in `claude` executables, to test one task done with
//! nobody there from the command line to the exit code, without the real CLI or a network.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;

use serde_json::Value;
use tempfile::TempDir;

/// What every stand-in does before a task: says its version and who is signed in, lists its
/// models when asked what it offers, and notes how it was started for the test to read.
const OPENING: &str = r#"#!/bin/sh
case "$1" in
  --version) echo "9.9.9 (Claude Code)"; exit 0 ;;
  auth) echo '{"loggedIn":'"${STUB_SIGNED_IN:-true}"',"authMethod":"claude.ai","subscriptionType":"max"}'; exit 0 ;;
esac
case " $* " in
  *" --permission-mode "*)
    printf '%s\n' "$@" > "$STUB_NOTES/args"
    pwd > "$STUB_NOTES/cwd"
    echo "key=${ANTHROPIC_API_KEY:-none}" > "$STUB_NOTES/key"
    ;;
esac
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*)
      id=$(printf '%s' "$line" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
      echo '{"type":"control_response","response":{"subtype":"success","request_id":"'"$id"'","response":{"models":[{"value":"default","resolvedModel":"claude-big-9","displayName":"Default","description":"Big 9"},{"value":"small","resolvedModel":"claude-small-9","displayName":"Small","description":"Small 9"}]}}}'
      ;;
    *'"type":"user"'*)
      printf '%s\n' "$line" > "$STUB_NOTES/prompt"
      echo '{"type":"system","subtype":"init","session_id":"s1","model":"claude-big-9","cwd":"/x","apiKeySource":"'"${STUB_KEY_SOURCE:-none}"'"}'
"#;

/// Does the task: writes a file where it was started, says so, and ends its turn.
const WORKS: &str = r#"
      echo done > answer.txt
      echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Wrote answer.txt."}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":5,"total_cost_usd":0.25,"usage":{"input_tokens":30,"output_tokens":20}}'
      ;;
  esac
done
"#;

/// Ends its turn in an error, as when the model cannot be reached.
const FAILS: &str = r#"
      echo '{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":5,"result":"The model could not be reached.","usage":{}}'
      ;;
  esac
done
"#;

/// Starts on the task and never says another word.
const HANGS: &str = r#"
      echo '{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Thinking."}]}}'
      ;;
  esac
done
"#;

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

/// A folder to work in that is a git repository, as a project is, beside a stand-in CLI.
struct Bench {
    dir: TempDir,
}

impl Bench {
    fn new(rest: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        for args in [
            &["init", "-q", "."][..],
            &[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=Test",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "start",
            ],
        ] {
            let done = Command::new("git")
                .args(args)
                .current_dir(&work)
                .output()
                .unwrap();
            assert!(done.status.success(), "git {args:?}");
        }
        let _guard = SPAWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let binary = dir.path().join("claude");
        write_executable(&binary, &format!("{OPENING}{rest}"));
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn note(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// Run the usual task with `extra` options, and wait for it to exit.
    fn run(&self, extra: &[&str]) -> Output {
        self.run_with(extra, &[])
    }

    /// The same, with `env` set for the stand-in CLI.
    fn run_with(&self, extra: &[&str], env: &[(&str, &str)]) -> Output {
        self.run_env(
            "Write answer.txt with the word done.",
            &self.path("work"),
            &self.path("claude"),
            extra,
            env,
        )
    }

    /// Run `task` in `folder` on the CLI at `claude`, and wait for it to exit.
    fn run_as(&self, task: &str, folder: &Path, claude: &Path, extra: &[&str]) -> Output {
        self.run_env(task, folder, claude, extra, &[])
    }

    fn run_env(
        &self,
        task: &str,
        folder: &Path,
        claude: &Path,
        extra: &[&str],
        env: &[(&str, &str)],
    ) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_arbor-server"));
        command
            .args(["run", "--task", task])
            .arg("-C")
            .arg(folder)
            .arg("--claude-bin")
            .arg(claude)
            .arg("--report")
            .arg(self.path("report.json"))
            .args(extra)
            // The other CLIs are not looked for on this machine, and no sign-in or log of
            // this machine's own is read.
            .env("ARBOR_CODEX_BIN", self.path("no-codex"))
            .env("ARBOR_GEMINI_BIN", self.path("no-agy"))
            .env("CLAUDE_CONFIG_DIR", self.path("claude-home"))
            .env("CODEX_HOME", self.path("codex-home"))
            .env("HOME", self.dir.path())
            .env("STUB_NOTES", self.dir.path())
            .env("ANTHROPIC_API_KEY", "not-a-real-key")
            .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = {
            let _guard = SPAWN
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            command.spawn().unwrap()
        };
        child.wait_with_output().unwrap()
    }

    fn report(&self) -> Value {
        serde_json::from_str(&self.note("report.json")).expect("a report was written")
    }
}

fn said(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn worktrees(folder: &Path) -> usize {
    let listed = Command::new("git")
        .args(["worktree", "list"])
        .current_dir(folder)
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout).lines().count()
}

#[test]
fn a_task_is_done_in_the_folder_itself_and_reported() {
    let bench = Bench::new(WORKS);
    let output = bench.run(&["--timeout", "60"]);
    assert_eq!(output.status.code(), Some(0), "{}", said(&output));

    // The work is where whoever handed the task over will look: in the folder, not in a
    // copy of the project made for the feature.
    let work = bench.path("work");
    assert_eq!(
        std::fs::read_to_string(work.join("answer.txt")).unwrap(),
        "done\n"
    );
    assert_eq!(worktrees(&work), 1);
    assert_eq!(
        PathBuf::from(bench.note("cwd").trim())
            .canonicalize()
            .unwrap(),
        work.canonicalize().unwrap()
    );

    // The architect was told the task and nothing ahead of it, and is never asked anything.
    let prompt: Value = serde_json::from_str(&bench.note("prompt")).unwrap();
    assert_eq!(
        prompt["message"]["content"][0]["text"],
        "Write answer.txt with the word done."
    );
    let args = bench.note("args");
    assert!(args.contains("bypassPermissions"), "{args}");
    // As a feature's architect is: with Arbor's own instructions on top of the CLI's.
    assert!(args.contains("--append-system-prompt"), "{args}");

    let report = bench.report();
    assert_eq!(report["result"], "finished");
    assert_eq!(report["problem"], Value::Null);
    assert_eq!(report["provider"], "claude");
    assert_eq!(report["model"], "claude-big-9");
    assert_eq!(report["team"], "own");
    assert_eq!(report["paid_by"], "login");
    assert_eq!(report["agents"], 1);
    assert_eq!(report["last_words"], "Wrote answer.txt.");
    assert_eq!(report["total"]["output"], 20);
    assert_eq!(report["total"]["cost_usd"], 0.25);
    assert_eq!(report["by_model"][0]["model"], "claude-big-9");
    assert_eq!(report["by_agent"][0]["name"], "Architect");

    // What happened was said as it went, for whoever keeps the log.
    let said = said(&output);
    assert!(said.contains("architect: Wrote answer.txt."), "{said}");
    // The key that would bill per token was kept from the CLI, as everywhere in Arbor.
    assert_eq!(bench.note("key").trim(), "key=none");
}

#[test]
fn an_api_key_reaches_the_cli_only_when_that_is_allowed() {
    let bench = Bench::new(WORKS);
    let output = bench.run(&["--allow-api-key"]);
    assert_eq!(output.status.code(), Some(0), "{}", said(&output));
    assert_eq!(bench.note("key").trim(), "key=not-a-real-key");
}

#[test]
fn a_cli_that_says_nobody_is_signed_in_is_tried_only_with_a_key_or_a_token() {
    let bench = Bench::new(WORKS);
    let signed_out = [("STUB_SIGNED_IN", "false")];
    // On a subscription, nobody signed in means no work can be done.
    let output = bench.run_with(&[], &signed_out);
    assert_eq!(output.status.code(), Some(1), "{}", said(&output));
    assert!(
        bench.report()["problem"]
            .as_str()
            .unwrap()
            .contains("not signed in")
    );
    assert_eq!(bench.note("prompt"), "");
    // With a key handed over, the CLI may work whatever it says of signing in.
    let output = bench.run_with(&["--allow-api-key"], &signed_out);
    assert_eq!(output.status.code(), Some(0), "{}", said(&output));
    assert!(said(&output).contains("Trying it all the same"));
    // So it may with a subscription's token handed over, and the key stays hidden.
    let token = [
        ("STUB_SIGNED_IN", "false"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "not-a-real-token"),
    ];
    let output = bench.run_with(&[], &token);
    assert_eq!(output.status.code(), Some(0), "{}", said(&output));
    assert_eq!(bench.note("key").trim(), "key=none");
}

#[test]
fn a_bare_agent_is_told_nothing_and_given_none_of_arbors_tools() {
    let bench = Bench::new(WORKS);
    let output = bench.run(&["--bare", "--model", "small"]);
    assert_eq!(output.status.code(), Some(0), "{}", said(&output));
    let args = bench.note("args");
    assert!(!args.contains("--append-system-prompt"), "{args}");
    assert!(!args.contains("--mcp-config"), "{args}");
    assert!(!args.contains("mcp__arbor"), "{args}");
    assert!(args.contains("--model\nsmall\n"), "{args}");
    let report = bench.report();
    assert_eq!(report["team"], "bare");
    assert_eq!(report["asked_model"], "small");
}

#[test]
fn a_team_from_a_file_is_the_architects_to_use() {
    let bench = Bench::new(WORKS);
    let team = bench.path("team.json");
    std::fs::write(
        &team,
        r#"{"name":"Build and test","description":"For code.","team":{"provider":"claude",
            "workers":[{"name":"tester","description":"Runs the tests.",
            "instructions":"Run the tests and say what failed.","model":"small"}]}}"#,
    )
    .unwrap();
    let output = bench.run(&["--team", team.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", said(&output));
    let args = bench.note("args");
    assert!(args.contains("--agents"), "{args}");
    assert!(args.contains("\"tester\""), "{args}");
    let report = bench.report();
    assert_eq!(report["team"], "set");
    assert_eq!(report["workers"][0], "tester");
}

#[test]
fn a_turn_that_ends_in_an_error_fails_the_task() {
    let bench = Bench::new(FAILS);
    let output = bench.run(&["--timeout", "60"]);
    assert_eq!(output.status.code(), Some(1), "{}", said(&output));
    let report = bench.report();
    assert_eq!(report["result"], "failed");
    assert!(report["problem"].is_string(), "{report}");
}

#[test]
fn a_task_still_going_when_its_time_is_up_is_stopped() {
    let bench = Bench::new(HANGS);
    let output = bench.run(&["--timeout", "3"]);
    assert_eq!(output.status.code(), Some(124), "{}", said(&output));
    assert_eq!(bench.report()["result"], "timed_out");
}

#[test]
fn a_cli_that_is_not_installed_fails_the_task_with_why() {
    let bench = Bench::new(WORKS);
    let output = bench.run_as("Do it.", &bench.path("work"), &bench.path("nowhere"), &[]);
    assert_eq!(output.status.code(), Some(1), "{}", said(&output));
    let report = bench.report();
    assert_eq!(report["result"], "failed");
    assert!(
        report["problem"].as_str().unwrap().contains("not found"),
        "{report}"
    );
}

#[test]
fn a_task_needs_words_and_a_folder_that_exists() {
    let bench = Bench::new(WORKS);
    let (work, claude) = (bench.path("work"), bench.path("claude"));
    let output = bench.run_as("  ", &work, &claude, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", said(&output));
    assert!(said(&output).contains("the task is empty"));
    let output = bench.run_as("Do it.", Path::new("/no/such/folder"), &claude, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", said(&output));
}
