//! Run one agent from the command line and print every event it reports, one JSON object per
//! line. For looking at what an adapter makes of a CLI, and for capturing protocol fixtures.
//!
//! ```sh
//! cargo run -p arbor-core --example drive -- codex --cwd . --wire-log /tmp/wire "List the files"
//! ```
//!
//! Options: `--cwd DIR`, `--model NAME`, `--mode default|accept-edits|plan|bypass`,
//! `--allow` or `--deny` (how to answer approvals; without either the first one ends the run),
//! `--role name=model=description=instructions` (repeatable), `--instructions TEXT`,
//! `--attachments DIR` (the folder of attached files, read without asking), `--resume ID`,
//! `--fork`, `--ephemeral`, `--wire-log DIR`, `--bin PATH`,
//! `--codex-config key=value` (repeatable), `--allow-api-key`, `--interrupt-after SECONDS`,
//! `--then TEXT` (a second message, sent when the first turn ends), `--linger SECONDS` (keep
//! the agent for a while after its last turn, to see what its sub-agents go on to do),
//! `--servers FILE` (tool servers to give the agent: a JSON list of them, each as
//! `{"name": …, "trusted": false, "call_timeout_secs": 150, "transport": {"kind": "command",
//! "program": …, "args": […], "env": [[name, value], …]}}` or with `"transport": {"kind":
//! "http", "url": …, "headers": [[name, value], …]}`), `--check-servers` (instead of running
//! an agent, have the CLI try those servers and print what it made of each), `--fold ROOM`
//! (give the agent every server but the first the way the application gives them to a CLI
//! with room for ROOM of their tools: the largest have their tools looked up).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use arbor_core::claude::ClaudeCode;
use arbor_core::codex::Codex;
use arbor_core::event::AgentEvent;
use arbor_core::gemini::Gemini;
use arbor_core::{AgentSpec, PermissionMode, Provider, Role, ToolServer};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let provider_name = args.next().unwrap_or_else(|| usage("which provider?"));
    let mut spec = AgentSpec::new(".");
    let mut prompts: Vec<String> = Vec::new();
    let mut answer: Option<bool> = None;
    let mut wire_log = None;
    let mut binary = None;
    let mut codex_config = Vec::new();
    let mut subscription_only = true;
    let mut interrupt_after = None;
    let mut linger = None;
    let mut check_servers = false;
    let mut fold = None;

    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .unwrap_or_else(|| usage(&format!("{arg} needs a value")))
        };
        match arg.as_str() {
            "--cwd" => spec.cwd = PathBuf::from(value()),
            "--model" => spec.model = Some(value()),
            "--mode" => {
                spec.permission_mode = match value().as_str() {
                    "default" => PermissionMode::Default,
                    "accept-edits" => PermissionMode::AcceptEdits,
                    "plan" => PermissionMode::Plan,
                    "bypass" => PermissionMode::Bypass,
                    other => usage(&format!("unknown mode {other}")),
                }
            }
            "--allow" => answer = Some(true),
            "--deny" => answer = Some(false),
            "--role" => {
                let text = value();
                let mut parts = text.splitn(4, '=');
                let mut part = || parts.next().unwrap_or_default().to_owned();
                let (name, model, description, instructions) = (part(), part(), part(), part());
                spec.team.push(Role {
                    name,
                    model: (!model.is_empty()).then_some(model),
                    effort: None,
                    runs_on: None,
                    description,
                    instructions,
                });
            }
            "--instructions" => spec.instructions = Some(value()),
            "--attachments" => spec.attachments = Some(PathBuf::from(value())),
            "--resume" => spec.resume = Some(value()),
            "--fork" => spec.fork = true,
            "--ephemeral" => spec.ephemeral = true,
            "--wire-log" => wire_log = Some(PathBuf::from(value())),
            "--bin" => binary = Some(PathBuf::from(value())),
            "--codex-config" => codex_config.push(value()),
            "--allow-api-key" => subscription_only = false,
            "--interrupt-after" => {
                interrupt_after = Some(value().parse::<f64>().unwrap_or_else(|_| usage("seconds")));
            }
            "--servers" => {
                let file = value();
                let text = std::fs::read_to_string(&file)
                    .unwrap_or_else(|error| usage(&format!("{file}: {error}")));
                let servers: Vec<ToolServer> = serde_json::from_str(&text)
                    .unwrap_or_else(|error| usage(&format!("{file}: {error}")));
                spec.tool_servers.extend(servers);
            }
            "--check-servers" => check_servers = true,
            "--fold" => fold = Some(value().parse::<usize>().unwrap_or_else(|_| usage("room"))),
            "--then" => prompts.push(value()),
            "--linger" => {
                linger = Some(value().parse::<f64>().unwrap_or_else(|_| usage("seconds")));
            }
            text if !text.starts_with("--") => prompts.insert(0, text.to_owned()),
            other => usage(&format!("unknown option {other}")),
        }
    }
    spec.cwd = spec
        .cwd
        .canonicalize()
        .unwrap_or_else(|_| usage("no such --cwd"));
    if let Some(dir) = &wire_log {
        std::fs::create_dir_all(dir).expect("creating the wire log directory");
    }

    // Kept for as long as the agent is: it is where the folded servers are reached.
    let _folds = fold.filter(|_| spec.tool_servers.len() > 1).map(|room| {
        let (folds, _task) = arbor_core::fold::Folds::serve(reqwest::Client::new())
            .expect("a free port for the folded servers");
        let theirs = spec.tool_servers.split_off(1);
        let theirs = folds.take("drive-example", theirs, spec.cwd.clone(), room);
        spec.tool_servers.extend(theirs);
        folds
    });

    let provider: Arc<dyn Provider> = match provider_name.as_str() {
        "claude" => Arc::new(ClaudeCode {
            binary: binary.unwrap_or_else(|| "claude".into()),
            subscription_only,
            wire_log_dir: wire_log,
            ..ClaudeCode::default()
        }),
        "codex" => Arc::new(Codex {
            binary: binary.unwrap_or_else(|| "codex".into()),
            subscription_only,
            wire_log_dir: wire_log,
            config: codex_config,
            ..Codex::default()
        }),
        "gemini" => Arc::new(Gemini {
            binary: binary.unwrap_or_else(|| "agy".into()),
            subscription_only,
            wire_log_dir: wire_log,
            ..Gemini::default()
        }),
        other => usage(&format!("unknown provider {other}")),
    };

    if check_servers {
        let Some(trying) = provider.check_servers(&spec.tool_servers, &spec.cwd) else {
            usage("this provider cannot try tool servers");
        };
        for report in trying.await {
            match report.problem {
                Some(problem) => println!("{}: not reached. {problem}", report.name),
                None => println!(
                    "{}: reached. Tools: {}",
                    report.name,
                    report.tools.join(", ")
                ),
            }
        }
        return;
    }
    if prompts.is_empty() {
        // Nothing to say: report what the provider offers instead.
        let info = provider.describe().await;
        println!("{}", serde_json::to_string_pretty(&info).unwrap());
        // And how much of the subscription is used, where the CLI says without a turn.
        if let Some(asking) = provider.limits() {
            println!("{}", serde_json::to_string_pretty(&asking.await).unwrap());
        }
        return;
    }

    let mut agent = match provider.spawn(&spec) {
        Ok(agent) => agent,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let control = agent.controller();
    let mut prompts = prompts.into_iter();
    control.prompt(prompts.next().expect("checked above"));
    if let Some(seconds) = interrupt_after {
        let control = control.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
            control.interrupt();
        });
    }

    while let Some(event) = agent.next_event().await {
        println!("{}", serde_json::to_string(&event).unwrap());
        match event {
            AgentEvent::PermissionRequest(request) => match answer {
                Some(allow) => control.permission(request.id, allow),
                None => control.shutdown(),
            },
            AgentEvent::TurnFinished(_) => match (prompts.next(), linger.take()) {
                (Some(next), _) => control.prompt(next),
                (None, Some(seconds)) => {
                    let control = control.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
                        control.shutdown();
                    });
                }
                (None, None) => control.shutdown(),
            },
            _ => {}
        }
    }
}

fn usage(problem: &str) -> ! {
    eprintln!(
        "{problem}\nusage: drive <claude|codex|gemini> [options] \"message\"   (see the top of examples/drive.rs)"
    );
    std::process::exit(2);
}
