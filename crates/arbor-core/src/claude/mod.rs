//! Adapter for the Claude Code CLI.
//!
//! Runs `claude` in its headless mode, where it speaks newline-delimited JSON on stdin and
//! stdout, and uses whatever login that CLI already has. That is how a Claude subscription is
//! used here: this crate never touches credentials itself.

mod decode;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::agent::{
    AgentCommand, AgentHandle, AgentSpec, ModelChoice, PermissionMode, PermissionSwitch, Provider,
    ProviderInfo, ProviderStatus, Role, ServerReport, SignInCommand, SpawnError, Stage, ToolServer,
    Transport, UsualEfforts,
};
use crate::event::{AgentEvent, NoticeLevel, RateLimit};
use crate::process::{Io, PrivateFile, pump, terminate, write_line};
use decode::{Decoder, Output};

#[derive(Debug, Clone)]
pub struct ClaudeCode {
    /// The `claude` executable: a name looked up on `PATH`, or a path.
    pub binary: PathBuf,
    /// Hide `ANTHROPIC_API_KEY` from the CLI so it uses its subscription login. With the key
    /// visible, headless Claude Code bills that API account instead, without asking.
    pub subscription_only: bool,
    /// Directory to copy each agent's raw output into, for debugging the protocol.
    pub wire_log_dir: Option<PathBuf>,
    /// Environment variables for the CLI, on top of this process's own. A desktop app started
    /// from the Dock needs this to hand over the `PATH` a terminal would have had.
    pub env: Vec<(String, String)>,
    /// What cards call this account of the CLI: "claude" for its usual one.
    pub name: String,
    /// What people call it.
    pub label: String,
    /// Where the CLI keeps its sign-in and everything else it remembers, for an account other
    /// than its usual one. `None` is wherever the CLI keeps them by itself.
    pub home: Option<PathBuf>,
}

impl Default for ClaudeCode {
    fn default() -> Self {
        Self {
            binary: PathBuf::from("claude"),
            subscription_only: true,
            wire_log_dir: None,
            env: Vec::new(),
            name: "claude".to_owned(),
            label: "Claude Code".to_owned(),
            home: None,
        }
    }
}

/// What a second account has in common with the first: how the CLI is set up, as against who
/// is signed in. Each is the usual account's own file or folder, which the new home points to.
const SHARED: [&str; 7] = [
    "settings.json",
    "CLAUDE.md",
    "skills",
    "agents",
    "commands",
    "plugins",
    "keybindings.json",
];

impl ClaudeCode {
    fn command(&self, spec: &AgentSpec) -> Command {
        let mut command = Command::new(&self.binary);
        command.args([
            "--print",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // Claude's own sub-agents report what they do, tagged with the call that spawned them.
            "--forward-subagent-text",
            // Permission prompts arrive as control requests on stdout instead of being denied.
            "--permission-prompt-tool",
            "stdio",
            // Never asking is not how it starts unless that is the mode, but the person can
            // change to it while the agent runs, which the CLI allows only when started so.
            "--allow-dangerously-skip-permissions",
        ]);
        // "default" is how the CLI's own list names leaving the choice to it.
        if let Some(model) = spec.model.as_deref().filter(|model| *model != "default") {
            command.args(["--model", model]);
        }
        if let Some(effort) = &spec.effort {
            command.args(["--effort", effort]);
        }
        if spec.fast {
            // As a setting for this session alone, so that the person's own settings files are
            // left as they are.
            command.args(["--settings", r#"{"fastMode":true}"#]);
        }
        match spec.permission_mode {
            PermissionMode::Default => {}
            PermissionMode::AcceptEdits => {
                command.args(["--permission-mode", "acceptEdits"]);
            }
            PermissionMode::Plan => {
                command.args(["--permission-mode", "plan"]);
            }
            PermissionMode::Bypass => {
                command.args(["--permission-mode", "bypassPermissions"]);
            }
        }
        if let Some(brief) = architect_brief(&spec.team, &spec.stages, spec.instructions.as_deref())
        {
            command.args(["--append-system-prompt", &brief]);
        }
        if let Some(session) = &spec.resume {
            command.args(["--resume", session]);
            if spec.fork {
                command.arg("--fork-session");
            }
        }
        if spec.ephemeral {
            command.arg("--no-session-persistence");
        }
        if spec.no_tools {
            // None of the CLI's own tools, and none of the tool servers the person set up in
            // it: only those given here, which for such an agent is none.
            command.args(["--tools", "", "--strict-mcp-config"]);
        }
        if spec.browser {
            // Claude in Chrome: the CLI's own tools for the browser, which reach it through
            // the extension the person has installed there. Started without it, the CLI
            // leaves them out whatever its own settings say.
            command.arg("--chrome");
        }
        for server in spec.tool_servers.iter().filter(|server| server.trusted) {
            // Every tool of such a server is approved ahead of time: the application's own,
            // and any the person said need not be asked about. What the servers are is said
            // by `give_servers`, once the CLI is about to be started.
            command.args(["--allowedTools", &format!("mcp__{}", server.name)]);
        }
        if !spec.team.is_empty() {
            // A sub-agent cannot start sub-agents the CLI's way, so one that has the
            // application's tools is told how to bring a helper in with them.
            let helpers = spec
                .tool_servers
                .iter()
                .any(|server| server.name == crate::servers::OWN)
                .then(crate::outside::for_a_sub_agent);
            // Claude Code's custom sub-agents: the agent delegates to these by name.
            let agents: serde_json::Map<String, serde_json::Value> = spec
                .team
                .iter()
                .map(|role| {
                    let mut agent = serde_json::json!({
                        "description": role.description,
                        // Its own instructions, then what to do when a task is beyond it.
                        "prompt": crate::raise::standing(&role.instructions),
                    });
                    if let Some(helpers) = &helpers {
                        agent["prompt"] = format!(
                            "{}\n\n{helpers}",
                            agent["prompt"].as_str().unwrap_or_default()
                        )
                        .into();
                    }
                    if let Some(model) = role.model.as_deref().filter(|m| *m != "default") {
                        agent["model"] = model.into();
                    }
                    if let Some(effort) = &role.effort {
                        agent["effort"] = effort.clone().into();
                    }
                    (role.name.clone(), agent)
                })
                .collect();
            command.args(["--agents", &serde_json::Value::Object(agents).to_string()]);
        }
        self.environment(&mut command);
        command
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Its own process group, so stopping the agent also stops the commands it started,
        // and a Ctrl-C aimed at the UI does not reach it.
        #[cfg(unix)]
        command.process_group(0);
        command
    }

    /// The environment every run of the CLI gets, so that asking it who is signed in gives the
    /// answer an agent would get.
    fn environment(&self, command: &mut Command) {
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        // After `env`, so that nothing set there can bring the key back.
        if self.subscription_only {
            command.env_remove("ANTHROPIC_API_KEY");
        }
        // Another account lives in a home of its own, sign-in and all.
        if let Some(home) = &self.home {
            command.env("CLAUDE_CONFIG_DIR", home);
        }
    }

    /// Where the usual account keeps what it remembers.
    fn usual_home(&self) -> Option<PathBuf> {
        let set = |name: &str| {
            self.env
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into())
                .or_else(|| std::env::var_os(name))
        };
        set("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".claude")))
    }

    /// The CLI started as an agent would be, to be asked about itself over its input and
    /// given nothing to do.
    fn session(&self) -> Command {
        let mut session = self.asking(&[
            "--print",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
        ]);
        session.stdin(Stdio::piped());
        #[cfg(unix)]
        session.process_group(0);
        session
    }

    /// The CLI run for an answer on its output rather than as an agent.
    fn asking(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.binary);
        command.args(args);
        self.environment(&mut command);
        command
            // Nowhere in particular: what is asked here has nothing to do with any project.
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }
}

/// Tell the CLI about `servers`: where each is and what it has to present there. Returns the
/// file it is told through, which has to be kept for as long as the CLI runs.
///
/// Nothing of a server is written on the command line, which every user of the machine can
/// read, and nothing it is trusted with goes in through the environment, which the CLI hands
/// on to every command its agent runs and every server it starts. The CLI is pointed at a
/// file only this user can read.
///
/// The CLI looks through what it reads there for references to environment variables, which
/// would change words the person meant as they wrote them. A value that looks like it has one
/// is therefore not written in the file: the CLI is referred to a variable holding it instead,
/// and what it is referred to it takes as it is. That holds for an address and for a command's
/// program, arguments and environment. A header's value it looks through a second time, so no
/// header is saved with such a value in the first place: see [`crate::servers`].
fn give_servers(
    command: &mut Command,
    servers: &[ToolServer],
) -> std::io::Result<Option<PrivateFile>> {
    if servers.is_empty() {
        return Ok(None);
    }
    let mut referred = Referred::default();
    let mut config = serde_json::Map::new();
    for server in servers {
        let entry = match &server.transport {
            Transport::Http { url, headers } => {
                let headers: serde_json::Map<String, Value> = headers
                    .iter()
                    .map(|(name, value)| (name.clone(), referred.write(value).into()))
                    .collect();
                serde_json::json!({ "type": "http", "url": referred.write(url), "headers": headers })
            }
            Transport::Command { program, args, env } => {
                let program = referred.write(program);
                let args: Vec<String> = args.iter().map(|arg| referred.write(arg)).collect();
                let env: serde_json::Map<String, Value> = env
                    .iter()
                    .map(|(name, value)| (name.clone(), referred.write(value).into()))
                    .collect();
                serde_json::json!({ "type": "stdio", "command": program, "args": args, "env": env })
            }
        };
        config.insert(server.name.clone(), entry);
    }
    let config = serde_json::json!({ "mcpServers": config });
    let told = PrivateFile::new(config.to_string().as_bytes())?;
    command.arg("--mcp-config").arg(told.path());
    for (at, value) in referred.0.into_iter().enumerate() {
        command.env(Referred::variable(at), value);
    }
    // One limit for every server: the longest any of them was promised, and a little over.
    let longest = servers
        .iter()
        .map(|server| server.call_timeout_secs)
        .max()
        .unwrap_or(0);
    if std::env::var_os("MCP_TOOL_TIMEOUT").is_none() {
        command.env("MCP_TOOL_TIMEOUT", ((longest + 30) * 1000).to_string());
    }
    Ok(Some(told))
}

/// Values the CLI is referred to rather than shown, in the order they came up.
#[derive(Default)]
struct Referred<'a>(Vec<&'a str>);

impl<'a> Referred<'a> {
    /// The environment variable the `at`-th of them goes in under.
    fn variable(at: usize) -> String {
        format!("ARBOR_SERVER_TEXT_{at}")
    }

    /// What to write in the file for `value`: the value itself, unless the CLI would read a
    /// reference into it, in which case a reference to a variable that holds it.
    fn write(&mut self, value: &'a str) -> String {
        if !value.contains("${") {
            return value.to_owned();
        }
        self.0.push(value);
        format!("${{{}}}", Self::variable(self.0.len() - 1))
    }
}

/// What the agent that leads `workers` is told about doing so and about the `stages` to do it
/// in, followed by any `extra` instructions of the person's own. `None` when there is nothing
/// to add to the CLI's defaults.
pub fn architect_brief(workers: &[Role], stages: &[Stage], extra: Option<&str>) -> Option<String> {
    let mut brief = String::new();
    if !workers.is_empty() {
        brief.push_str(
            "You are the architect of a small team. Do the thinking yourself: understand the \
             request, plan the work, and split it into self-contained tasks. Hand each task that \
             fits a worker to that worker with the Agent tool rather than doing it yourself, and \
             run independent tasks in parallel. A worker sees nothing but the brief you write, so \
             make each brief complete. Check what comes back before relying on it: you are \
             responsible for the result.\n\n\
             Your workers, by the name to pass as subagent_type:\n",
        );
        for role in workers {
            brief.push_str(&format!("- {}: {}\n", role.name, role.description.trim()));
        }
        brief.push('\n');
        brief.push_str(&crate::raise::brief(Some(
            "To give a worker more for one task, start it again with the Agent tool's `effort` \
             or `model` parameter set, along with its subagent_type as before. They hold for \
             that one task, and take the values the tool lists.",
        )));
        brief.push('\n');
        brief.push_str(&crate::raise::usual(workers));
    }
    if let Some(plan) = crate::plan::brief(stages, workers, str::to_owned) {
        if !brief.is_empty() {
            brief.push('\n');
        }
        brief.push_str(&plan);
        brief.push('\n');
    }
    if let Some(extra) = extra.map(str::trim).filter(|extra| !extra.is_empty()) {
        if !brief.is_empty() {
            brief.push('\n');
        }
        brief.push_str(extra);
    }
    (!brief.is_empty()).then_some(brief)
}

/// How long the CLI gets to answer each thing it is asked about itself.
const DESCRIBE_DEADLINE: Duration = Duration::from_secs(20);

/// What the CLI printed when run with `command`, if it ran and finished in time.
async fn output_of(mut command: Command) -> Option<String> {
    let child = command.spawn().ok()?;
    let output = timeout(DESCRIBE_DEADLINE, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Who the CLI says is signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Login {
    signed_in: bool,
    /// Who, and on what plan, in a few words.
    account: Option<String>,
}

/// `subscriptionType` as people say it: "max" is the Max plan.
fn plan(kind: &str) -> Option<String> {
    let kind = kind.trim();
    let mut letters = kind.chars();
    let first = letters.next()?;
    Some(format!(
        "{}{} plan",
        first.to_uppercase(),
        letters.as_str().replace('_', " ")
    ))
}

/// What `claude auth status --json` says. `None` if it is not that command's output, as from
/// a CLI too old to have it.
fn login_from(status: &str) -> Option<Login> {
    let status: Value = serde_json::from_str(status.trim()).ok()?;
    let signed_in = status["loggedIn"].as_bool()?;
    let text = |name: &str| status[name].as_str().filter(|text| !text.trim().is_empty());
    let method = text("authMethod").unwrap_or_default();
    let account = if !signed_in {
        None
    } else if method.contains("api") || method.contains("console") {
        // The key itself is hidden from agents, but one the CLI was given another way is not.
        Some("API account, billed per token".to_owned())
    } else {
        let plan = text("subscriptionType").and_then(plan);
        match (text("email"), plan) {
            (Some(email), Some(plan)) => Some(format!("{email} · {plan}")),
            (Some(email), None) => Some(email.to_owned()),
            (None, Some(plan)) => Some(plan),
            (None, None) => Some("Signed in".to_owned()),
        }
    };
    Some(Login { signed_in, account })
}

/// The models in the CLI's answer to being initialised: what its own model picker offers the
/// account that is signed in, each with the effort levels it can be asked for.
///
/// Its "default" entry names the model it recommends to the account, which is not the one it
/// runs when the person's own settings name another. `applied` is the one it says it would
/// run with none asked for, and is what that entry is taken to stand for.
fn models_from(answer: &Value, applied: Option<&str>) -> Vec<ModelChoice> {
    let listed = answer["models"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut models: Vec<ModelChoice> = listed
        .iter()
        .filter_map(|model| {
            let id = model["value"].as_str().filter(|id| !id.is_empty())?;
            let efforts = if model["supportsEffort"].as_bool().unwrap_or(false) {
                model["supportedEffortLevels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|level| level.as_str().map(str::to_owned))
                    .collect()
            } else {
                Vec::new()
            };
            Some(ModelChoice {
                id: id.to_owned(),
                label: model["displayName"].as_str().unwrap_or(id).to_owned(),
                note: model["description"].as_str().map(str::to_owned),
                default: id == "default",
                delegates: true,
                resolved: applied
                    .filter(|_| id == "default")
                    .or(model["resolvedModel"].as_str())
                    // "claude-fable-5-2[1m]" is the same model with more room.
                    .map(|version| version.split('[').next().unwrap_or(version).to_owned()),
                efforts,
                default_effort: None,
                fast: model["supportsFastMode"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    // And it takes the effort levels and fast mode of that model, not of the one recommended.
    if let Some(at) = models.iter().position(|model| model.default) {
        let same = (models.iter())
            .find(|model| !model.default && model.resolved == models[at].resolved)
            .map(|model| (model.efforts.clone(), model.fast));
        if let Some((efforts, fast)) = same {
            models[at].efforts = efforts;
            models[at].fast = fast;
        }
    }
    models
}

/// The models offered when the CLI will not say which it has: the names it resolves to its
/// current models itself, so they do not go stale.
fn usual_models() -> Vec<ModelChoice> {
    [
        ("opus", "Opus", "Most capable. For the architect."),
        ("sonnet", "Sonnet", "Balanced. For well-specified changes."),
        (
            "haiku",
            "Haiku",
            "Fastest and cheapest. For looking things up and checking.",
        ),
    ]
    .into_iter()
    .map(|(id, label, note)| ModelChoice {
        id: id.to_owned(),
        label: label.to_owned(),
        note: Some(note.to_owned()),
        default: false,
        delegates: true,
        resolved: None,
        efforts: ["low", "medium", "high"].map(str::to_owned).to_vec(),
        default_effort: None,
        fast: false,
    })
    .collect()
}

/// Start the CLI as an agent would be, ask it to describe itself, and let it go without
/// sending it anything to do. `None` if it stopped talking before answering.
async fn ask_about(mut child: Child) -> Option<(Value, Option<String>)> {
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    let start = serde_json::json!({ "subtype": "initialize" });
    let answer = ask(&mut stdin, &mut lines, "arbor-describe", start)
        .await
        // An older CLI answers a question it does not know with an error.
        .filter(|answer| answer["subtype"] == "success")
        .map(|answer| answer["response"].clone());
    // The model it would run with none asked for, which its settings decide. A CLI that does
    // not say is not waited on for long: its list is worth having without it.
    let mut applied = None;
    if answer.is_some() {
        let look = serde_json::json!({ "subtype": "get_settings" });
        let settings = timeout(
            APPLIED_PATIENCE,
            ask(&mut stdin, &mut lines, "arbor-applied", look),
        );
        applied = settings.await.ok().flatten().and_then(|settings| {
            settings["response"]["applied"]["model"]
                .as_str()
                .map(str::to_owned)
        });
    }
    drop(stdin);
    terminate(&mut child).await;
    Some((answer?, applied))
}

/// How long the CLI gets to say which model its settings have it run.
const APPLIED_PATIENCE: Duration = Duration::from_secs(5);

/// Put one question to a freshly started CLI, by the name the CLI knows it under, and let it
/// go. `None` if it stopped before answering, or did not know the question.
async fn ask_once(mut child: Child, question: &str) -> Option<Value> {
    const ID: &str = "arbor-describe";
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    write_line(
        &mut stdin,
        &serde_json::json!({
            "type": "control_request",
            "request_id": ID,
            "request": { "subtype": question },
        }),
    )
    .await
    .ok()?;
    let mut answer = None;
    while let Some(line) = lines.next_line().await.ok()? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if message["type"] == "control_response" && message["response"]["request_id"] == ID {
            // An older CLI answers a question it does not know with an error.
            if message["response"]["subtype"] == "success" {
                answer = Some(message["response"]["response"].clone());
            }
            break;
        }
    }
    drop(stdin);
    terminate(&mut child).await;
    answer
}

/// How long the CLI gets to answer each question about the effort a model runs at. Switching
/// to a model it names by its full version can take it a second or two.
const EFFORT_PATIENCE: Duration = Duration::from_secs(10);

/// Ask the CLI, one model at a time, what effort it would run each of `models` at with none
/// asked for, and let it go. It works that out from the model and the person's settings, so
/// it is asked rather than guessed: it switches to the model and says what it would send. The
/// questions go one after another, since it answers them in no particular order. Stops at the
/// first it does not answer in time; what it said before that is kept.
async fn ask_efforts(mut child: Child, models: &[String]) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    if let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) {
        let mut lines = BufReader::new(stdout).lines();
        for (at, model) in models.iter().enumerate() {
            let id = format!("arbor-model-{at}");
            let switch = serde_json::json!({ "subtype": "set_model", "model": model });
            let switched = timeout(EFFORT_PATIENCE, ask(&mut stdin, &mut lines, &id, switch));
            let Some(switched) = switched.await.ok().flatten() else {
                break;
            };
            if switched["subtype"] != "success" {
                continue;
            }
            let id = format!("arbor-effort-{at}");
            let look = serde_json::json!({ "subtype": "get_settings" });
            let settings = timeout(EFFORT_PATIENCE, ask(&mut stdin, &mut lines, &id, look));
            let Some(settings) = settings.await.ok().flatten() else {
                break;
            };
            if settings["subtype"] == "success" {
                let applied = &settings["response"]["applied"];
                found.push((model.clone(), applied["effort"].as_str().map(str::to_owned)));
            }
        }
    }
    terminate(&mut child).await;
    found
}

/// Put `request` to the CLI as `id`, and wait for its answer: the whole response, so that
/// whether it succeeded can be seen. `None` if it stopped talking first.
async fn ask(
    stdin: &mut ChildStdin,
    lines: &mut Lines<BufReader<ChildStdout>>,
    id: &str,
    request: Value,
) -> Option<Value> {
    let message =
        serde_json::json!({ "type": "control_request", "request_id": id, "request": request });
    write_line(stdin, &message).await.ok()?;
    while let Some(line) = lines.next_line().await.ok()? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if message["type"] == "control_response" && message["response"]["request_id"] == id {
            return Some(message["response"].clone());
        }
    }
    None
}

/// How long a running CLI gets to say what its servers' tools are before the requests waiting
/// on that are put to the person instead.
const LISTING_PATIENCE: Duration = Duration::from_secs(10);

/// How long the CLI gets to reach the servers it is asked to try. A server run through a
/// package runner may have to be fetched first.
const CHECK_DEADLINE: Duration = Duration::from_secs(45);
/// How long between looks at servers that are still being reached.
const CHECK_EVERY: Duration = Duration::from_millis(700);

/// Ask the CLI what became of the servers called `names`, again and again until it has reached
/// each or given up on it, or time is up, and let it go. What it said of its servers the last
/// time it answered: nothing if it never did.
async fn ask_servers(mut child: Child, names: &[String]) -> Vec<Value> {
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Vec::new();
    };
    let mut lines = BufReader::new(stdout).lines();
    let deadline = tokio::time::Instant::now() + CHECK_DEADLINE;
    let mut said = Vec::new();
    for round in 0u32.. {
        let id = format!("arbor-servers-{round}");
        let request = serde_json::json!({
            "type": "control_request",
            "request_id": id,
            "request": { "subtype": "mcp_status" },
        });
        if write_line(&mut stdin, &request).await.is_err() {
            break;
        }
        let answer = tokio::time::timeout_at(deadline, async {
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if message["type"] == "control_response" && message["response"]["request_id"] == id
                {
                    return Some(message["response"].clone());
                }
            }
            None
        })
        .await;
        // Out of time, gone quiet, or a CLI that does not know the question.
        let Ok(Some(answer)) = answer else { break };
        if answer["subtype"] != "success" {
            break;
        }
        said = answer["response"]["mcpServers"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let settled = names.iter().all(|name| {
            said.iter()
                .find(|server| server["name"] == name.as_str())
                .is_some_and(|server| server["status"] != "pending")
        });
        if settled || tokio::time::Instant::now() + CHECK_EVERY >= deadline {
            break;
        }
        tokio::time::sleep(CHECK_EVERY).await;
    }
    drop(stdin);
    terminate(&mut child).await;
    said
}

/// Point `home` at each of the settings the account in `usual` has, so that the two behave
/// alike in everything but who is signed in. What is already in `home` is left as it is.
fn share_settings(usual: &Path, home: &Path) {
    for shared in SHARED {
        let (theirs, ours) = (usual.join(shared), home.join(shared));
        if theirs.exists() && ours.symlink_metadata().is_err() {
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(&theirs, &ours);
            #[cfg(not(unix))]
            let _ = (&theirs, &ours);
        }
    }
}

impl Provider for ClaudeCode {
    fn name(&self) -> &str {
        &self.name
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn kind(&self) -> &str {
        "claude"
    }

    fn another(&self, name: &str, label: &str, home: &Path) -> Option<Arc<dyn Provider>> {
        std::fs::create_dir_all(home).ok()?;
        if let Some(usual) = self.usual_home().filter(|usual| usual != home) {
            share_settings(&usual, home);
        }
        Some(Arc::new(Self {
            name: name.to_owned(),
            label: label.to_owned(),
            home: Some(home.to_owned()),
            ..self.clone()
        }))
    }

    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>> {
        let mut version = self.asking(&["--version"]);
        let status = self.asking(&["auth", "status", "--json"]);
        let mut session = self.session();
        let binary = self.binary.display().to_string();
        let mut info = ProviderInfo::checking(self);
        Box::pin(async move {
            let answer = match version.spawn() {
                Ok(child) => timeout(DESCRIBE_DEADLINE, child.wait_with_output()).await,
                Err(error) => Ok(Err(error)),
            };
            match answer {
                Ok(Ok(output)) if output.status.success() => {
                    // "2.1.333 (Claude Code)"
                    info.version = String::from_utf8_lossy(&output.stdout)
                        .split_whitespace()
                        .next()
                        .map(str::to_owned);
                }
                Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                    info.status = ProviderStatus::Unavailable;
                    info.problem = Some(format!(
                        "The Claude Code CLI (`{binary}`) was not found. Install it, then sign \
                         in here."
                    ));
                    return info;
                }
                _ => {
                    info.status = ProviderStatus::Unavailable;
                    info.problem = Some(format!("`{binary} --version` did not run properly."));
                    return info;
                }
            }

            // Who is signed in, and what the CLI offers them: asked at the same time, since
            // each means starting it.
            let described = async {
                match session.spawn() {
                    Ok(child) => timeout(DESCRIBE_DEADLINE, ask_about(child))
                        .await
                        .ok()
                        .flatten(),
                    Err(_) => None,
                }
            };
            let (status, described) = tokio::join!(output_of(status), described);
            info.models = described
                .as_ref()
                .map(|(answer, applied)| models_from(answer, applied.as_deref()))
                .unwrap_or_default();
            if info.models.is_empty() {
                info.models = usual_models();
            }
            info.status = ProviderStatus::Ready;
            // A CLI too old to say who is signed in is taken at its word when it is used.
            if let Some(login) = status.as_deref().and_then(login_from) {
                info.account = login.account;
                if !login.signed_in {
                    info.status = ProviderStatus::Unavailable;
                    info.needs_sign_in = true;
                    info.problem = Some(
                        "Claude Code is not signed in, or its sign-in has expired.".to_owned(),
                    );
                }
            }
            info
        })
    }

    fn usual_efforts(&self, models: Vec<String>) -> Option<UsualEfforts> {
        let mut session = self.session();
        Some(Box::pin(async move {
            match session.spawn() {
                Ok(child) => ask_efforts(child, &models).await,
                Err(_) => Vec::new(),
            }
        }))
    }

    fn can_have_another(&self) -> bool {
        true
    }

    fn executable(&self) -> String {
        self.binary
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn sign_out(&self) -> Option<Command> {
        Some(self.asking(&["auth", "logout"]))
    }

    fn sign_in(&self) -> Option<SignInCommand> {
        let mut command = Command::new(&self.binary);
        command.args(["auth", "login"]);
        self.environment(&mut command);
        Some(SignInCommand {
            command,
            // The page it sends people to when their browser cannot come back by itself shows
            // a code, which it reads from its input.
            accepts_code: true,
        })
    }

    fn brief(&self, spec: &AgentSpec) -> Option<String> {
        architect_brief(&spec.team, &spec.stages, spec.instructions.as_deref())
    }

    // Its brief and its sub-agents are arguments of the process, given each time it starts.
    fn briefs_again(&self) -> bool {
        true
    }

    fn switches_live(&self) -> bool {
        true
    }

    fn permission_switch(&self, _from: PermissionMode, _to: PermissionMode) -> PermissionSwitch {
        PermissionSwitch::Live
    }

    fn limits(&self) -> Option<Pin<Box<dyn Future<Output = Option<RateLimit>> + Send>>> {
        // The CLI is started as it is to be described, asked the one thing, and let go.
        let mut session = self.session();
        Some(Box::pin(async move {
            let child = session.spawn().ok()?;
            let answer = timeout(DESCRIBE_DEADLINE, ask_once(child, "get_usage"))
                .await
                .ok()??;
            decode::limits_from(&answer)
        }))
    }

    fn takes_servers(&self) -> bool {
        true
    }

    fn check_servers(
        &self,
        servers: &[ToolServer],
        cwd: &Path,
    ) -> Option<Pin<Box<dyn Future<Output = Vec<ServerReport>> + Send>>> {
        // Started as an agent would be, with these servers and no others, and never given
        // anything to do.
        let mut command = Command::new(&self.binary);
        command.args([
            "--print",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--strict-mcp-config",
        ]);
        let told = give_servers(&mut command, servers);
        self.environment(&mut command);
        command
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let names: Vec<String> = servers.iter().map(|server| server.name.clone()).collect();
        Some(Box::pin(async move {
            // Kept until the CLI has gone: it is what the CLI reads the servers from.
            let started = told.and_then(|told| Ok((command.spawn()?, told)));
            let found = match started {
                Ok((child, _told)) => ask_servers(child, &names).await,
                Err(error) => {
                    let why = format!("Claude Code could not be started: {error}");
                    return names
                        .into_iter()
                        .map(|name| ServerReport {
                            name,
                            tools: Vec::new(),
                            problem: Some(why.clone()),
                        })
                        .collect();
                }
            };
            names
                .into_iter()
                .map(|name| {
                    let said = found.iter().find(|server| server["name"] == name.as_str());
                    decode::server_report(name, said)
                })
                .collect()
        }))
    }

    fn spawn(&self, spec: &AgentSpec) -> Result<AgentHandle, SpawnError> {
        if !spec.cwd.is_dir() {
            return Err(SpawnError::BadCwd(spec.cwd.clone()));
        }
        let binary = self.binary.display().to_string();
        let mut command = self.command(spec);
        let told =
            give_servers(&mut command, &spec.tool_servers).map_err(|source| SpawnError::Io {
                binary: binary.clone(),
                source,
            })?;
        let mut child = command.spawn().map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                SpawnError::NotFound {
                    provider: "Claude Code",
                    binary: binary.clone(),
                }
            } else {
                SpawnError::Io {
                    binary: binary.clone(),
                    source,
                }
            }
        })?;

        let pid = child.id();
        let stdin = child.stdin.take().expect("stdin was piped");
        let (io_tx, io_rx) = mpsc::unbounded_channel();
        pump(
            child.stdout.take().expect("stdout was piped"),
            io_tx.clone(),
            true,
        );
        pump(child.stderr.take().expect("stderr was piped"), io_tx, false);

        let wire_log = self
            .wire_log_dir
            .as_ref()
            .zip(child.id())
            .map(|(dir, pid)| dir.join(format!("claude-{pid}.wire.ndjson")));
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let decoder = Decoder::new(spec);
        tokio::spawn(async move {
            run(child, stdin, io_rx, command_rx, event_tx, wire_log, decoder).await;
            // What the CLI read its tool servers from goes once the CLI has.
            drop(told);
        });
        Ok(AgentHandle {
            commands: command_tx,
            events: event_rx,
            pid,
        })
    }
}

async fn run(
    mut child: Child,
    mut stdin: ChildStdin,
    mut io: mpsc::UnboundedReceiver<Io>,
    mut commands: mpsc::UnboundedReceiver<AgentCommand>,
    events: mpsc::UnboundedSender<AgentEvent>,
    wire_log: Option<PathBuf>,
    mut decoder: Decoder,
) {
    let mut wire_log = match wire_log {
        Some(path) => tokio::fs::File::create(path).await.ok(),
        None => None,
    };
    let mut out = Output::default();
    // What the CLI and its servers say in their own words can quote a server's address, key
    // and all: it is cut back to the site before anything is shown or kept.
    let addresses = decoder.addresses().clone();
    // Since when the CLI has owed an answer about its servers' tools, which requests to use
    // one wait on. It answers at once; one that never did would leave them waiting unseen.
    let mut asked_at: Option<tokio::time::Instant> = None;

    'session: loop {
        asked_at = match (decoder.is_listing(), asked_at) {
            (true, None) => Some(tokio::time::Instant::now()),
            (true, since) => since,
            (false, _) => None,
        };
        let out_of_patience = async {
            match asked_at {
                Some(since) => tokio::time::sleep_until(since + LISTING_PATIENCE).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            message = io.recv() => match message {
                Some(Io::Stdout(line)) => {
                    if let Some(log) = &mut wire_log {
                        let kept = decode::without_secrets(&line);
                        let _ = log.write_all(format!("{kept}\n").as_bytes()).await;
                    }
                    decoder.line(&line, &mut out);
                }
                Some(Io::Stderr(line)) => stderr_notice(&line, &mut out),
                Some(Io::StdoutClosed) | None => break 'session,
            },
            command = commands.recv() => match command {
                // A dropped handle means nobody is listening: stop the agent too.
                Some(AgentCommand::Shutdown) | None => break 'session,
                Some(command) => decoder.command(command, &mut out),
            },
            () = out_of_patience => decoder.give_up_listing(&mut out),
        }
        for reply in out.replies.drain(..) {
            if write_line(&mut stdin, &reply).await.is_err() {
                break 'session;
            }
        }
        for event in out.events.drain(..) {
            if events.send(addresses.hide_in(event)).is_err() {
                break 'session;
            }
        }
    }

    // End of input is how the CLI is asked to finish.
    drop(stdin);
    let code = terminate(&mut child).await;

    // Whatever was printed on the way out often says why it exited.
    while let Ok(Some(message)) = timeout(Duration::from_millis(200), io.recv()).await {
        match message {
            Io::Stdout(line) => decoder.line(&line, &mut out),
            Io::Stderr(line) => stderr_notice(&line, &mut out),
            Io::StdoutClosed => {}
        }
    }
    for event in out.events.drain(..) {
        let _ = events.send(addresses.hide_in(event));
    }
    let _ = events.send(AgentEvent::Exited { code });
}

fn stderr_notice(line: &str, out: &mut Output) {
    if !line.trim().is_empty() {
        out.events.push(AgentEvent::Notice {
            level: NoticeLevel::Warn,
            text: line.to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Role;
    use std::ffi::OsStr;

    fn args(spec: &AgentSpec) -> Vec<String> {
        ClaudeCode::default()
            .command(spec)
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_plain_spec_asks_for_the_headless_protocol_and_nothing_else() {
        assert_eq!(
            args(&AgentSpec::new("/work")),
            [
                "--print",
                "--output-format",
                "stream-json",
                "--input-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--forward-subagent-text",
                "--permission-prompt-tool",
                "stdio",
                "--allow-dangerously-skip-permissions",
            ]
        );
    }

    #[test]
    fn spec_settings_become_flags() {
        let spec = AgentSpec {
            model: Some("sonnet".into()),
            permission_mode: PermissionMode::AcceptEdits,
            instructions: Some("You are the architect.".into()),
            resume: Some("abc".into()),
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        for expected in [
            ["--model", "sonnet"],
            ["--permission-mode", "acceptEdits"],
            ["--append-system-prompt", "You are the architect."],
            ["--resume", "abc"],
        ] {
            assert!(
                args.windows(2).any(|pair| pair == expected),
                "{expected:?} missing from {args:?}"
            );
        }
    }

    #[test]
    fn the_model_and_effort_chosen_for_each_agent_reach_the_cli() {
        let spec = AgentSpec {
            model: Some("claude-opus-5-5".into()),
            effort: Some("xhigh".into()),
            team: vec![Role {
                name: "checker".into(),
                description: "Checks.".into(),
                instructions: "You check.".into(),
                model: Some("haiku".into()),
                effort: Some("low".into()),
                runs_on: None,
            }],
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--model", "claude-opus-5-5"])
        );
        assert!(args.windows(2).any(|pair| pair == ["--effort", "xhigh"]));
        let at = args.iter().position(|arg| arg == "--agents").unwrap();
        let agents: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        assert_eq!(agents["checker"]["model"], "haiku");
        assert_eq!(agents["checker"]["effort"], "low");

        // "default" is the CLI's name for leaving the choice to it, not a model to ask for.
        let spec = AgentSpec {
            model: Some("default".into()),
            ..AgentSpec::new("/work")
        };
        let args = self::args(&spec);
        assert!(!args.contains(&"--model".to_owned()), "{args:?}");
        assert!(!args.contains(&"--effort".to_owned()), "{args:?}");
    }

    #[test]
    fn fast_mode_reaches_the_cli_only_when_asked_for() {
        let spec = AgentSpec {
            fast: true,
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--settings", r#"{"fastMode":true}"#]),
            "{args:?}"
        );
        assert_eq!(args.iter().filter(|arg| *arg == "--settings").count(), 1);

        let args = self::args(&AgentSpec::new("/work"));
        assert!(!args.contains(&"--settings".to_owned()), "{args:?}");
    }

    #[test]
    fn the_stages_to_work_in_are_part_of_what_the_architect_is_told() {
        let worker = |name: &str| Role {
            name: name.into(),
            description: "Does its part.".into(),
            instructions: String::new(),
            model: None,
            effort: None,
            runs_on: None,
        };
        let spec = AgentSpec {
            team: vec![worker("builder"), worker("reviewer")],
            stages: vec![
                crate::agent::Stage {
                    name: "Build".into(),
                    workers: vec!["builder".into()],
                    back_to: None,
                    max_rounds: 3,
                    closing: false,
                    at: None,
                },
                crate::agent::Stage {
                    name: "Review".into(),
                    workers: vec!["reviewer".into()],
                    back_to: Some(0),
                    max_rounds: 1,
                    closing: false,
                    at: None,
                },
            ],
            instructions: Some("Prefer small changes.".into()),
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        let at = args
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .unwrap();
        let brief = &args[at + 1];
        // Who the workers are, then the order to use them in, then the person's own words.
        let (workers, plan, own) = (
            brief.find("- builder: Does its part.").unwrap(),
            brief.find("1. Build: builder.").unwrap(),
            brief.find("Prefer small changes.").unwrap(),
        );
        assert!(workers < plan && plan < own, "{brief}");
        assert!(brief.contains("go back to stage 1 (Build)"), "{brief}");
        assert!(brief.contains("Go back at most once"), "{brief}");
    }

    #[cfg(unix)]
    #[test]
    fn another_account_is_the_same_cli_with_a_home_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let usual = dir.path().join("usual");
        std::fs::create_dir_all(usual.join("skills")).unwrap();
        std::fs::write(usual.join("settings.json"), "{}").unwrap();
        std::fs::write(usual.join(".credentials.json"), "the first account's").unwrap();
        let claude = ClaudeCode {
            env: vec![("CLAUDE_CONFIG_DIR".into(), usual.display().to_string())],
            ..ClaudeCode::default()
        };
        assert_eq!((claude.name(), claude.kind()), ("claude", "claude"));

        let home = dir.path().join("accounts/claude-2");
        let second = claude.another("claude-2", "Claude Code 2", &home).unwrap();
        assert_eq!(
            (second.name(), second.label(), second.kind()),
            ("claude-2", "Claude Code 2", "claude")
        );
        // How the CLI is set up is shared with the usual account; who is signed in is not.
        let linked = |name: &str| {
            home.join(name)
                .symlink_metadata()
                .is_ok_and(|meta| meta.file_type().is_symlink())
        };
        assert!(linked("settings.json") && linked("skills"));
        assert!(
            !home.join("CLAUDE.md").exists(),
            "the usual account has none"
        );
        assert!(!home.join(".credentials.json").exists());

        // Everything the second account runs is pointed at its own home, whatever the
        // environment said before.
        let sign_in = second.sign_in().unwrap();
        let at = sign_in
            .command
            .as_std()
            .get_envs()
            .filter(|(name, _)| *name == OsStr::new("CLAUDE_CONFIG_DIR"))
            .last()
            .and_then(|(_, value)| value.map(PathBuf::from));
        assert_eq!(at.as_deref(), Some(home.as_path()));
        // Setting it up again later, as when the application restarts, changes nothing.
        assert!(claude.another("claude-2", "Claude Code 2", &home).is_some());
        assert!(linked("settings.json"));
    }

    #[test]
    fn who_is_signed_in_is_read_from_the_clis_own_answer() {
        // As a CLI whose sign-in ran out answers.
        let out = r#"{ "loggedIn": false, "authMethod": "none", "apiProvider": "firstParty" }"#;
        assert_eq!(
            login_from(out),
            Some(Login {
                signed_in: false,
                account: None
            })
        );
        let subscription = r#"{ "loggedIn": true, "authMethod": "claude.ai",
            "email": "ada@example.com", "subscriptionType": "max" }"#;
        assert_eq!(
            login_from(subscription).unwrap().account.as_deref(),
            Some("ada@example.com · Max plan")
        );
        let nameless = r#"{ "loggedIn": true, "authMethod": "claude.ai" }"#;
        assert_eq!(
            login_from(nameless).unwrap().account.as_deref(),
            Some("Signed in")
        );
        let key = r#"{ "loggedIn": true, "authMethod": "api_key" }"#;
        assert_eq!(
            login_from(key).unwrap().account.as_deref(),
            Some("API account, billed per token")
        );
        // An older CLI, which has no such command and prints its help instead.
        assert_eq!(login_from("Usage: claude [options]"), None);
        assert_eq!(login_from("{}"), None);
    }

    #[test]
    fn the_models_offered_are_the_ones_the_cli_lists() {
        let answer = serde_json::json!({ "models": [
            { "value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)",
              "description": "Use the default model", "supportsEffort": true,
              "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
              "supportsFastMode": true },
            { "value": "haiku", "resolvedModel": "claude-haiku-5-5", "displayName": "Haiku",
              "description": "Fastest", "supportsEffort": false, "supportedEffortLevels": ["low"] },
            { "displayName": "Nameless" },
        ] });
        let models = models_from(&answer, None);
        assert_eq!(
            models.len(),
            2,
            "one without a name to pass cannot be chosen"
        );
        assert_eq!(models[0].id, "default");
        assert!(models[0].default);
        assert_eq!(models[0].resolved.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(models[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert!(models[0].fast);
        assert_eq!(models[1].label, "Haiku");
        assert!(!models[1].fast, "it does not say it takes fast mode");
        assert!(!models[1].default);
        assert!(
            models[1].efforts.is_empty(),
            "it says it takes no effort level"
        );
        assert!(models_from(&serde_json::json!({}), None).is_empty());
        // The person's settings have it run another model than the one it recommends, so
        // "default" stands for that one.
        let models = models_from(&answer, Some("claude-fable-5-2[1m]"));
        assert_eq!(models[0].resolved.as_deref(), Some("claude-fable-5-2"));
        assert_eq!(models[1].resolved.as_deref(), Some("claude-haiku-5-5"));
        let models = models_from(&answer, Some("claude-haiku-5-5"));
        assert!(models[0].efforts.is_empty(), "the model it runs takes none");
        assert!(!models[0].fast, "nor fast mode");
    }

    #[test]
    fn a_team_is_passed_as_custom_agents() {
        let spec = AgentSpec {
            team: vec![
                Role {
                    name: "explorer".into(),
                    description: "Finds things.".into(),
                    instructions: "You only read.".into(),
                    model: Some("haiku".into()),
                    effort: None,
                    runs_on: None,
                },
                Role {
                    name: "builder".into(),
                    description: "Changes code.".into(),
                    instructions: "You implement the brief.".into(),
                    model: None,
                    effort: None,
                    runs_on: None,
                },
            ],
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        let at = args.iter().position(|arg| arg == "--agents").unwrap();
        let agents: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        assert_eq!(
            agents,
            serde_json::json!({
                "explorer": {
                    "description": "Finds things.",
                    // Its own instructions, then what to do when a task is beyond it.
                    "prompt": crate::raise::standing("You only read."),
                    "model": "haiku",
                },
                // No model: the worker inherits the delegating agent's.
                "builder": {
                    "description": "Changes code.",
                    "prompt": crate::raise::standing("You implement the brief."),
                },
            })
        );
    }

    #[test]
    fn workers_can_ask_for_more_and_the_architect_can_give_it() {
        let spec = AgentSpec {
            team: vec![
                Role {
                    name: "builder".into(),
                    description: "Changes code.".into(),
                    instructions: "You implement the brief.".into(),
                    model: Some("sonnet".into()),
                    effort: Some("low".into()),
                    runs_on: None,
                },
                Role {
                    name: "checker".into(),
                    description: "Checks.".into(),
                    instructions: String::new(),
                    model: None,
                    effort: None,
                    runs_on: None,
                },
            ],
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        // Each worker is told to stop and ask, whatever else it was told.
        let at = args.iter().position(|arg| arg == "--agents").unwrap();
        let agents: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
        for worker in ["builder", "checker"] {
            let prompt = agents[worker]["prompt"].as_str().unwrap();
            assert!(
                prompt.contains("Begin your answer with the line \"Needs more:\""),
                "{prompt}"
            );
        }
        // The architect is told how to grant it for one task, and what each worker has now.
        let at = args
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .unwrap();
        let brief = &args[at + 1];
        assert!(
            brief.contains("the Agent tool's `effort` or `model` parameter"),
            "{brief}"
        );
        assert!(
            brief.contains("\n- builder: sonnet, effort low\n"),
            "{brief}"
        );
        assert!(
            brief.contains("\n- checker: the model you run on, effort the usual\n"),
            "{brief}"
        );

        // With no workers of the person's design, nothing is said of any of it.
        assert_eq!(architect_brief(&[], &[], None), None);
    }

    #[test]
    fn an_agent_that_is_only_asked_something_is_started_with_no_tools() {
        let spec = AgentSpec {
            no_tools: true,
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        assert!(args.windows(2).any(|pair| pair == ["--tools", ""]));
        // Nor the tool servers the person set up in the CLI itself.
        assert!(args.contains(&"--strict-mcp-config".to_owned()));
        let usual = super::tests::args(&AgentSpec::new("/work"));
        assert!(!usual.contains(&"--tools".to_owned()));
        assert!(!usual.contains(&"--strict-mcp-config".to_owned()));
    }

    #[test]
    fn a_copy_of_a_conversation_is_asked_for_with_fork_flags() {
        let spec = AgentSpec {
            resume: Some("abc".into()),
            fork: true,
            ephemeral: true,
            ..AgentSpec::new("/work")
        };
        let args = args(&spec);
        assert!(args.windows(2).any(|pair| pair == ["--resume", "abc"]));
        assert!(args.contains(&"--fork-session".to_owned()));
        assert!(args.contains(&"--no-session-persistence".to_owned()));

        // Forking means nothing without a conversation to fork.
        let spec = AgentSpec {
            fork: true,
            ..AgentSpec::new("/work")
        };
        assert!(!self::args(&spec).contains(&"--fork-session".to_owned()));
    }

    #[test]
    fn the_browser_is_offered_only_to_an_agent_allowed_it() {
        let spec = AgentSpec::new("/work");
        assert!(!args(&spec).contains(&"--chrome".to_owned()));

        let spec = AgentSpec {
            browser: true,
            ..AgentSpec::new("/work")
        };
        assert!(args(&spec).contains(&"--chrome".to_owned()));
    }

    #[test]
    fn tool_servers_are_told_in_a_private_file_and_not_on_the_command_line() {
        let spec = AgentSpec {
            tool_servers: vec![
                ToolServer::own("arbor", "http://127.0.0.1:4000/mcp", "s3cret-token", 150),
                // One the person set up at a web address, to be asked about first.
                ToolServer {
                    name: "linear".into(),
                    transport: Transport::Http {
                        url: "https://mcp.example.com/s/k3y-in-the-address/mcp".into(),
                        headers: vec![("X-Api-Key".into(), "h3ader-key".into())],
                    },
                    trusted: false,
                    call_timeout_secs: 60,
                },
                // And one run as a command, which they said need not be asked about.
                ToolServer {
                    name: "notes".into(),
                    transport: Transport::Command {
                        program: "/opt/notes server".into(),
                        args: vec!["--root".into(), "${HOME}/notes".into()],
                        env: vec![("NOTES_KEY".into(), "env-k3y".into())],
                    },
                    trusted: true,
                    call_timeout_secs: 60,
                },
            ],
            ..AgentSpec::new("/work")
        };
        let mut command = ClaudeCode::default().command(&spec);
        let told = give_servers(&mut command, &spec.tool_servers)
            .unwrap()
            .expect("there are servers to tell of");
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let env: Vec<(String, String)> = command
            .as_std()
            .get_envs()
            .filter_map(|(key, value)| {
                Some((
                    key.to_string_lossy().into_owned(),
                    value?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        // Nothing they are trusted with is where another user, or anything the CLI starts,
        // could read it.
        for hidden in [
            "s3cret-token",
            "k3y-in-the-address",
            "h3ader-key",
            "env-k3y",
        ] {
            assert!(
                args.iter().all(|arg| !arg.contains(hidden)),
                "{hidden} in {args:?}"
            );
            assert!(
                env.iter().all(|(_, value)| !value.contains(hidden)),
                "{hidden} in {env:?}"
            );
        }
        let approved: Vec<&str> = args
            .windows(2)
            .filter(|pair| pair[0] == "--allowedTools")
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(approved, ["mcp__arbor", "mcp__notes"]);

        let at = args.iter().position(|arg| arg == "--mcp-config").unwrap();
        assert_eq!(Path::new(&args[at + 1]), told.path());
        let config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(told.path()).unwrap()).unwrap();
        assert_eq!(
            config,
            serde_json::json!({ "mcpServers": {
                "arbor": {
                    "type": "http",
                    "url": "http://127.0.0.1:4000/mcp",
                    "headers": { "Authorization": "Bearer s3cret-token" },
                },
                "linear": {
                    "type": "http",
                    "url": "https://mcp.example.com/s/k3y-in-the-address/mcp",
                    "headers": { "X-Api-Key": "h3ader-key" },
                },
                "notes": {
                    "type": "stdio",
                    "command": "/opt/notes server",
                    // The CLI would read this as a reference and fill it in. Referred to a
                    // variable that holds it, it takes it as the person wrote it.
                    "args": ["--root", "${ARBOR_SERVER_TEXT_0}"],
                    "env": { "NOTES_KEY": "env-k3y" },
                },
            } })
        );
        let variable = |name: &str| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(variable("ARBOR_SERVER_TEXT_0"), Some("${HOME}/notes"));
        assert_eq!(variable("ARBOR_SERVER_TEXT_1"), None);
        // Long enough for the slowest tool, with room to spare.
        if std::env::var_os("MCP_TOOL_TIMEOUT").is_none() {
            assert_eq!(variable("MCP_TOOL_TIMEOUT"), Some("180000"));
        }

        // The file goes when the agent it was written for has.
        let path = told.path().to_owned();
        drop(told);
        assert!(!path.exists());

        // With no servers, none of this is said.
        let mut plain = ClaudeCode::default().command(&AgentSpec::new("/work"));
        assert!(give_servers(&mut plain, &[]).unwrap().is_none());
        assert!(plain.as_std().get_envs().all(|(key, value)| {
            // Only what every run of the CLI gets: the key it is kept from.
            value.is_none() && key == OsStr::new("ANTHROPIC_API_KEY")
        }));
        assert!(
            plain
                .as_std()
                .get_args()
                .all(|arg| arg != OsStr::new("--mcp-config"))
        );
    }

    #[test]
    fn the_api_key_is_hidden_unless_opted_out() {
        let removes_key = |claude: &ClaudeCode| {
            claude
                .command(&AgentSpec::new("/work"))
                .as_std()
                .get_envs()
                .any(|(name, value)| name == OsStr::new("ANTHROPIC_API_KEY") && value.is_none())
        };
        assert!(removes_key(&ClaudeCode::default()));
        assert!(!removes_key(&ClaudeCode {
            subscription_only: false,
            ..ClaudeCode::default()
        }));
    }
}
