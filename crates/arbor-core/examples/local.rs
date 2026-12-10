//! Find the model servers running on this computer, try a model, or hand one a task, from the
//! command line. For seeing what Arbor makes of a local model without starting a feature.
//!
//! ```sh
//! cargo run -p arbor-core --example local
//! cargo run -p arbor-core --example local -- --url localhost:11434 --model qwen3:4b --try
//! cargo run -p arbor-core --example local -- --url localhost:11434 --model qwen3:4b \
//!     --cwd . --mode bypass "Say which branch this is and how many files have changed."
//! ```
//!
//! With no task, it looks in the usual places and lists the servers and models it finds. With
//! `--url` and no `--model`, it lists that server's models. With a task, every event of the
//! worker is printed, one JSON object per line, and then what an architect would be told.
//!
//! Options: `--url ADDRESS`, `--model NAME`, `--key KEY`, `--cwd DIR`,
//! `--mode default|accept-edits|plan|bypass`, `--allow` or `--deny` (how to answer when the
//! worker asks; without either it is refused), `--effort LEVEL` (how hard to think, in the
//! server's words), `--capable` (the limits of a capable model rather than a small one),
//! `--sees` (it reads pictures, so with the `computer` feature it may use the computer),
//! `--try` (find out whether the model uses tools and how fast it is), `--brief` (print what an
//! architect is told about such a model).

use std::path::PathBuf;
use std::sync::Arc;

use arbor_core::PermissionMode;
use arbor_core::event::AgentEvent;
use arbor_core::local::chat::{self, Endpoint};
use arbor_core::local::worker::{self, Answers, Job, Limits, Outside};
use arbor_core::local::{self, LocalModel, Strength, find};
use tokio::sync::{Notify, mpsc};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let (mut url, mut model, mut key, mut effort) = (None, None, None, None);
    let mut cwd = PathBuf::from(".");
    let mut mode = PermissionMode::Default;
    let mut answer = false;
    let mut strength = Strength::Small;
    let mut sees = false;
    let (mut try_it, mut brief) = (false, false);
    let mut task = None;

    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .unwrap_or_else(|| usage(&format!("{arg} needs a value")))
        };
        match arg.as_str() {
            "--url" => url = Some(value()),
            "--model" => model = Some(value()),
            "--key" => key = Some(value()),
            "--effort" => effort = Some(value()),
            "--cwd" => cwd = PathBuf::from(value()),
            "--mode" => {
                mode = match value().as_str() {
                    "default" => PermissionMode::Default,
                    "accept-edits" => PermissionMode::AcceptEdits,
                    "plan" => PermissionMode::Plan,
                    "bypass" => PermissionMode::Bypass,
                    other => usage(&format!("unknown mode {other}")),
                }
            }
            "--allow" => answer = true,
            "--deny" => answer = false,
            "--capable" => strength = Strength::Capable,
            "--sees" => sees = true,
            "--try" => try_it = true,
            "--brief" => brief = true,
            flag if flag.starts_with("--") => usage(&format!("unknown option {flag}")),
            _ => task = Some(arg),
        }
    }
    let http = chat::client().unwrap_or_else(|error| usage(&error));

    let Some(url) = url else {
        let found = find::find(&http).await;
        if found.is_empty() {
            println!("No model server was found in the usual places on this computer.");
        }
        for server in found {
            print_server(&server);
        }
        return;
    };
    let url = local::address(&url).unwrap_or_else(|why| usage(&why));
    let Some(model) = model else {
        match find::models_at(&http, &url, key.as_deref()).await {
            Ok(server) => print_server(&server),
            Err(why) => eprintln!("{why}"),
        }
        return;
    };
    let at = Endpoint {
        url: url.clone(),
        model: model.clone(),
        key,
        at_once: 1,
    };

    if brief {
        let known = LocalModel {
            id: 1,
            name: "local".into(),
            url: url.clone(),
            model: model.clone(),
            enabled: true,
            strength,
            tasks: String::new(),
            effort: effort.clone(),
            tools: None,
            sees: None,
            at_once: 1,
        };
        println!(
            "{}",
            local::brief(&[known], "local_task").unwrap_or_default()
        );
        return;
    }
    if try_it {
        match find::reach(&http, &at).await {
            Ok(()) => println!("It is there."),
            Err(why) => println!("{why}"),
        }
        let tried = find::try_model(&http, &at, effort.as_deref()).await;
        println!(
            "{}",
            serde_json::to_string_pretty(&tried).unwrap_or_default()
        );
        return;
    }
    let Some(task) = task else {
        usage("give a task, or --try");
    };
    let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
    let (told, mut events) = mpsc::unbounded_channel();
    let answers = Answers::default();
    let outside = Outside {
        events: told,
        answers: answers.clone(),
        stop: Arc::new(Notify::new()),
    };
    let job = Job {
        id: "local-1".into(),
        at,
        role: Some("local".into()),
        title: task
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect(),
        task,
        cwd,
        permission: mode,
        effort,
        limits: Limits::of(strength),
        instructions: None,
        servers: Vec::new(),
        without: Vec::new(),
        attachments: None,
        sees,
    };
    let printing = tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            // The pieces an answer arrives in are told again whole.
            if matches!(event, AgentEvent::TextDelta { .. }) {
                continue;
            }
            println!("{}", serde_json::to_string(&event).unwrap_or_default());
            if let AgentEvent::PermissionRequest(request) = event {
                let waiting = answers.lock().unwrap().remove(&request.id);
                if let Some(waiting) = waiting {
                    let _ = waiting.send(answer);
                }
            }
        }
    });
    let done = worker::run(&http, job, outside).await;
    let _ = printing.await;
    println!("\n{}", done.told("local", &model));
}

fn print_server(server: &find::Found) {
    println!("{} at {}", server.label, server.url);
    for model in &server.models {
        let note = model
            .note
            .as_deref()
            .map(|note| format!("  ({note})"))
            .unwrap_or_default();
        let elsewhere = if model.elsewhere {
            "  [runs elsewhere, not on this computer]"
        } else {
            ""
        };
        println!("  {}{note}{elsewhere}", model.id);
    }
}

fn usage(problem: &str) -> ! {
    eprintln!(
        "{problem}\nusage: local [--url ADDRESS] [--model NAME] [--key KEY] [--cwd DIR] \
         [--mode default|accept-edits|plan|bypass] [--allow|--deny] [--effort LEVEL] [--capable] [--sees] \
         [--try] [--brief] [TASK]"
    );
    std::process::exit(2);
}
