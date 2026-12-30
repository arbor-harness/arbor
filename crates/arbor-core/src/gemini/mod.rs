//! Adapter for Gemini, through Google's Antigravity CLI.
//!
//! Runs `agy acp`, the interface editors use to put their own window on Antigravity: the Agent
//! Client Protocol, JSON-RPC on stdin and stdout. It uses whatever sign-in that CLI already
//! has, which is how a Google AI Pro or Ultra plan, and with it Gemini 4 Neon, is used here:
//! this crate never touches credentials itself. Google's terms allow exactly this, running the
//! unmodified CLI behind another interface, and nothing more: its sign-in is not to be taken
//! out and used anywhere else.

mod decode;
mod follow;

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::agent::ToolServer;
use crate::agent::{
    AgentCommand, AgentHandle, AgentSpec, ModelChoice, PermissionMode, PermissionSwitch, Provider,
    ProviderInfo, ProviderStatus, Role, SignInCommand, SpawnError, Stage, WorkerModels,
};
use crate::event::{AgentEvent, NoticeLevel, RateLimit, RateWindow};
use crate::process::{Io, pump, remember, terminate, write_line};
use decode::{Decoder, EFFORTS, Opening, Output};
use follow::Follower;

/// How often the notes the CLI keeps of its sub-agents are looked at while any is at work.
const FOLLOW_EVERY: Duration = Duration::from_millis(700);

/// How long the CLI gets to say whether anyone is signed in, and then which models it has.
const DESCRIBE_DEADLINE: Duration = Duration::from_secs(20);
/// How long a try of the tool servers may take in all, and how long the CLI is given to ask
/// for the ones it has not, once its session is open. It asks within a second or two.
const TRY_DEADLINE: Duration = Duration::from_secs(40);
const ASK_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct Gemini {
    /// The Antigravity CLI's executable, `agy`: a name looked up on `PATH`, or a path.
    pub binary: PathBuf,
    /// Keep the CLI to its Google sign-in. Shown a Gemini API key or told to use Google Cloud
    /// credentials, it can be set up to bill those per token instead.
    pub subscription_only: bool,
    /// Directory to copy each agent's raw output into, for debugging the protocol.
    pub wire_log_dir: Option<PathBuf>,
    /// Environment variables for the CLI, on top of this process's own. A desktop app started
    /// from the Dock needs this to hand over the `PATH` a terminal would have had.
    pub env: Vec<(String, String)>,
    /// The directory the CLI keeps its notes of each conversation in, which is where what its
    /// sub-agents do is read from. `None` for where it keeps them unless told otherwise,
    /// `~/.gemini/antigravity-cli`.
    pub notes_dir: Option<PathBuf>,
}

impl Default for Gemini {
    fn default() -> Self {
        Self {
            binary: PathBuf::from("agy"),
            subscription_only: true,
            wire_log_dir: None,
            env: Vec::new(),
            notes_dir: None,
        }
    }
}

impl Gemini {
    /// The CLI run with `args`, in the environment every run of it gets.
    fn cli(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.binary);
        command.args(args);
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        // After `env`, so that nothing set there can bring them back.
        if self.subscription_only {
            command
                .env_remove("GEMINI_API_KEY")
                .env_remove("AGY_ADC_AUTH");
        }
        command
    }

    /// `agy acp`, set up the way every use of it here needs.
    fn server(&self) -> Command {
        let mut command = self.cli(&["acp"]);
        command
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

    fn command(&self, spec: &AgentSpec) -> Command {
        let mut command = self.server();
        if !spec.tool_servers.is_empty() {
            // Only then does it take tool servers from whoever runs it. Which servers, and
            // what each is to be sent, are said over its input when the session is opened:
            // command lines are visible to every user of the machine.
            command.arg("--process-per-session");
        }
        if spec.permission_mode == PermissionMode::Bypass {
            command.arg("--dangerously-skip-permissions");
        }
        command.current_dir(&spec.cwd);
        command
    }

    fn opening(&self, spec: &AgentSpec) -> Opening {
        let mut opening = Opening::new(
            spec,
            architect_brief(&spec.team, &spec.stages, spec.instructions.as_deref()),
            self.subscription_only,
        );
        // When this process began, which no other process of the same conversation shares.
        let began = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_micros())
            .unwrap_or_default();
        opening.run = format!("{began:x}");
        opening
    }
}

/// What the agent that leads `workers` is told about doing so, followed by any `extra`
/// instructions of the person's own. `None` when there is nothing to add to the CLI's defaults.
///
/// Antigravity's kinds of sub-agent are files in the project, which are the person's and not
/// for an application to write. So the architect is told each worker's standing instructions
/// and asked to pass them on itself, to a sub-agent of its own kind. A sub-agent runs on the
/// architect's model: Antigravity has no way to give one a model of its own. What it then does
/// is not said over the protocol, and is read from the notes the CLI keeps ([`follow`]).
pub fn architect_brief(workers: &[Role], stages: &[Stage], extra: Option<&str>) -> Option<String> {
    let mut brief = String::new();
    if !workers.is_empty() {
        brief.push_str(
            "The person you are working for has set up a team for this work and asks you to \
             lead it as its architect. Do the thinking yourself: understand the request, plan \
             the work, and split it into self-contained tasks. Hand each task that fits a worker \
             to that worker rather than doing it yourself, and run independent tasks in \
             parallel. Check what comes back before relying on it: you are responsible for the \
             result.\n\n\
             To hand a task to a worker, start a sub-agent of your own kind (`self`) and give \
             it a brief made of: the worker's name as written below, then that worker's standing \
             instructions as written below, word for word, then the task, then the paragraph \
             in quotes further down. A worker sees nothing but this brief, so make it \
             complete.\n\n",
        );
        brief.push_str(&format!(
            "The paragraph every such brief ends with, word for word: \"{}\"\n\n",
            crate::raise::closing().replace('"', "'")
        ));
        brief.push_str(&crate::raise::brief(None));
        brief.push_str("\nYour workers:\n");
        for role in workers {
            brief.push_str(&format!(
                "\n- `{}`: {}\n",
                role.name,
                role.description.trim()
            ));
            if !role.instructions.trim().is_empty() {
                brief.push_str(&format!(
                    "  standing instructions: {}\n",
                    role.instructions.trim()
                ));
            }
        }
    }
    if let Some(plan) = crate::plan::brief(stages, workers, |name| format!("`{name}`")) {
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

impl Provider for Gemini {
    fn name(&self) -> &str {
        "gemini"
    }

    fn label(&self) -> &str {
        "Gemini"
    }

    fn brief(&self, spec: &AgentSpec) -> Option<String> {
        architect_brief(&spec.team, &spec.stages, spec.instructions.as_deref())
    }

    fn worker_models(&self) -> WorkerModels {
        WorkerModels::Architects
    }

    fn permission_switch(&self, from: PermissionMode, _to: PermissionMode) -> PermissionSwitch {
        // A process started never to ask cannot be made to ask again, so it is started again.
        // Going to never asking needs no such thing: what it asks from then on is allowed.
        if from == PermissionMode::Bypass {
            PermissionSwitch::Restart
        } else {
            PermissionSwitch::Live
        }
    }

    // There is no `check_servers`: Antigravity starts the servers a session is opened with
    // and says nothing of how that went. Neither its answers, nor its log, nor `agy mcp list`
    // tell a server that started from one that did not (1.5.23). But it asks each for its
    // tools as the session opens, before any prompt (1.5.27), and its agents are given the
    // servers at addresses of the application's, where that asking is seen. So a session is
    // opened and sent nothing: an idle one uses none of the subscription.
    fn open_unprompted(
        &self,
        servers: &[ToolServer],
        cwd: &Path,
        asked: Pin<Box<dyn Future<Output = ()> + Send>>,
    ) -> Option<crate::agent::Opening> {
        let mut command = self.server();
        // What it logs as it goes is not read here, and unread it would fill up and stop it.
        command
            .arg("--process-per-session")
            .current_dir(cwd)
            .stderr(Stdio::null());
        let servers: Vec<Value> = servers.iter().map(decode::GivenServer::told_of).collect();
        let cwd = cwd.display().to_string();
        let binary = self.binary.display().to_string();
        Some(Box::pin(async move {
            let mut child = command
                .spawn()
                .map_err(|error| format!("`{binary}` could not be started: {error}."))?;
            let opened = timeout(TRY_DEADLINE, open_idle(&mut child, servers, cwd, asked)).await;
            // Its input is closed by now, which is how it is told to go.
            terminate(&mut child).await;
            // Out of time with a server slow to answer: what was asked for by then stands.
            opened.unwrap_or(Ok(()))
        }))
    }

    fn takes_servers(&self) -> bool {
        true
    }

    // Antigravity hands the model every tool of every server, and no more than about 110 of
    // them: with 124 it left out 15 of the application's own 29, and with 329 all but 3
    // (1.5.25). It says nothing of which, to the model or anyone else.
    fn looks_tools_up(&self) -> bool {
        true
    }

    fn spawn(&self, spec: &AgentSpec) -> Result<AgentHandle, SpawnError> {
        if !spec.cwd.is_dir() {
            return Err(SpawnError::BadCwd(spec.cwd.clone()));
        }
        let binary = self.binary.display().to_string();
        let mut child = self.command(spec).spawn().map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                SpawnError::NotFound {
                    provider: "Antigravity",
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
            .map(|(dir, pid)| dir.join(format!("gemini-{pid}.wire.ndjson")));
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let decoder = Decoder::new(self.opening(spec));
        let follower = Follower::new(self.notes_dir.clone().or_else(follow::usual_notes));
        tokio::spawn(run(
            child,
            stdin,
            io_rx,
            command_rx,
            event_tx,
            wire_log,
            (decoder, follower),
        ));
        Ok(AgentHandle {
            commands: command_tx,
            events: event_rx,
            pid,
        })
    }

    fn executable(&self) -> String {
        self.binary
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn describe(&self) -> Pin<Box<dyn Future<Output = ProviderInfo> + Send>> {
        let mut server = self.server();
        let mut models = self.cli(&["models"]);
        let binary = self.binary.display().to_string();
        let mut info = ProviderInfo::checking(self);
        Box::pin(async move {
            let unavailable = |info: &mut ProviderInfo, why: String| {
                info.status = ProviderStatus::Unavailable;
                info.problem = Some(why);
            };
            let child = match server.spawn() {
                Ok(child) => child,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    unavailable(
                        &mut info,
                        format!(
                            "Gemini runs through Google's Antigravity CLI (`{binary}`), which \
                             was not found. Install it from antigravity.google, then sign in \
                             here."
                        ),
                    );
                    return info;
                }
                Err(error) => {
                    unavailable(
                        &mut info,
                        format!("`{binary}` could not be started: {error}."),
                    );
                    return info;
                }
            };
            let Ok(Some(found)) = timeout(DESCRIBE_DEADLINE, ask_about(child)).await else {
                unavailable(
                    &mut info,
                    format!(
                        "`{binary} acp` did not answer. Arbor needs a recent Antigravity CLI; \
                         this was written against 1.5.21."
                    ),
                );
                return info;
            };
            info.version = found.version;
            if !found.signed_in {
                unavailable(&mut info, "Gemini is not signed in.".to_owned());
                info.needs_sign_in = true;
                return info;
            }
            info.status = ProviderStatus::Ready;
            info.account = Some("Google account".to_owned());

            // Which models it has depends on the plan of whoever is signed in, so the CLI is
            // asked rather than a list kept here. One too old to say can still run agents on
            // its default.
            models
                .current_dir(std::env::temp_dir())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            if let Ok(child) = models.spawn()
                && let Ok(Ok(output)) = timeout(DESCRIBE_DEADLINE, child.wait_with_output()).await
            {
                info.models = models_from(&String::from_utf8_lossy(&output.stdout));
            }
            info
        })
    }

    fn limits(&self) -> Option<Pin<Box<dyn Future<Output = Option<RateLimit>> + Send>>> {
        let mut usage = self.cli(&["usage", "--json"]);
        usage
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        Some(Box::pin(async move {
            let child = usage.spawn().ok()?;
            let output = timeout(DESCRIBE_DEADLINE, child.wait_with_output())
                .await
                .ok()?
                .ok()?;
            limits_from(&String::from_utf8_lossy(&output.stdout))
        }))
    }

    fn sign_in(&self) -> Option<SignInCommand> {
        // Its sign-in for a terminal: it says which page to open, and reads back the code that
        // page gives the person.
        Some(SignInCommand {
            command: self.cli(&["acp", "--login"]),
            accepts_code: true,
        })
    }
}

/// The limits in what `agy usage --json` prints. Antigravity keeps limits for each group of
/// models, more than one for a group that is limited over five hours as well as over a week,
/// and says how much of each is left rather than how much is used. `None` if it named none,
/// as a CLI too old to be asked does.
fn limits_from(printed: &str) -> Option<RateLimit> {
    let said: Value = serde_json::from_str(printed.trim()).ok()?;
    let groups = said["command"]["data"]["groups"].as_array()?;
    let named = |group: &Value| group["name"].as_str().unwrap_or_default().to_owned();
    // The limits on Gemini's own models are the provider's. Antigravity runs other makers'
    // models too, each with limits of their own, and those are told apart by their group.
    let own = match groups.as_slice() {
        [only] => Some(named(only)),
        several => several
            .iter()
            .map(named)
            .find(|name| name.to_lowercase().contains("gemini")),
    };
    let mut windows = Vec::new();
    for group in groups {
        let of_group = named(group);
        let apart = own.as_deref() != Some(of_group.as_str());
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            let Some(left) = bucket["remaining_fraction"].as_f64() else {
                continue;
            };
            let said = bucket["window"]
                .as_str()
                .or(bucket["id"].as_str())
                .unwrap_or("limit");
            // The interface has words of its own for a window whose length is known. One
            // that says nothing of its length is called what Antigravity calls it.
            let (window, label) = match minutes_in(said) {
                Some(300) => ("five_hour".to_owned(), None),
                Some(10080) => ("seven_day".to_owned(), None),
                Some(minutes) => (format!("{minutes}_minutes"), None),
                None => (
                    said.to_owned(),
                    bucket["name"]
                        .as_str()
                        .map(|name| name.trim().trim_end_matches("Remaining").trim().to_owned())
                        .filter(|name| !name.is_empty()),
                ),
            };
            windows.push(RateWindow {
                name: if apart {
                    format!("{window}_{of_group}")
                } else {
                    window
                },
                utilization: Some((1.0 - left).clamp(0.0, 1.0)),
                resets_at: bucket["reset_time"]
                    .as_str()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| at.timestamp()),
                label,
                group: apart.then_some(of_group.clone()),
            });
        }
    }
    (!windows.is_empty()).then_some(RateLimit {
        status: None,
        windows,
    })
}

/// How long a window runs, from what Antigravity calls it: "weekly", "daily", "5h",
/// "five_hour", "7-day". `None` for a name that does not say.
fn minutes_in(window: &str) -> Option<i64> {
    const COUNTS: [&str; 7] = ["one", "two", "three", "four", "five", "six", "seven"];
    let window = window.to_lowercase();
    let unit = |word: &str| match word.trim_start_matches(['-', '_', ' ']) {
        "h" | "hr" | "hrs" | "hour" | "hours" | "hourly" => Some(60),
        "d" | "day" | "days" | "daily" => Some(1440),
        "w" | "wk" | "week" | "weeks" | "weekly" => Some(10080),
        "m" | "min" | "mins" | "minute" | "minutes" => Some(1),
        _ => None,
    };
    if let Some(minutes) = unit(&window) {
        return Some(minutes);
    }
    let digits = window.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let count: i64 = window[..digits].parse().ok()?;
        return Some(count * unit(&window[digits..])?);
    }
    COUNTS
        .iter()
        .zip(1..)
        .find_map(|(word, count)| Some(count * unit(window.strip_prefix(word)?)?))
}

/// The models in what `agy models` prints: on each line the name to ask for a model by, and
/// what it is called. Antigravity names a model once for each effort it can be asked for
/// ("gemini-4-neon-high", "Gemini 4 Neon (High)"); those are brought together as one model
/// with its efforts.
fn models_from(listing: &str) -> Vec<ModelChoice> {
    let mut models: Vec<ModelChoice> = Vec::new();
    for line in listing.lines() {
        // A line that begins with anything else is the CLI talking, not a model.
        let Some(id) = line
            .split_whitespace()
            .next()
            .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
            .filter(|word| is_model_id(word))
        else {
            continue;
        };
        let name = line
            .replacen(id, "", 1)
            .replace("(default)", "")
            .trim_matches(|c: char| c.is_whitespace() || "-–—:|•*`".contains(c))
            .to_owned();
        let level = id
            .rsplit_once('-')
            .filter(|(_, level)| EFFORTS.contains(level));
        let (base, name) = match level {
            // "Gemini 4 Neon (High)" is the model "Gemini 4 Neon".
            Some((base, _)) => (
                base,
                match name.rsplit_once('(') {
                    Some((before, _)) if name.ends_with(')') => before.trim().to_owned(),
                    _ => name,
                },
            ),
            None => (id, name),
        };
        let at = match models.iter().position(|model| model.id == base) {
            Some(at) => at,
            None => {
                models.push(ModelChoice {
                    id: base.to_owned(),
                    label: if name.is_empty() {
                        base.to_owned()
                    } else {
                        name
                    },
                    note: None,
                    default: false,
                    delegates: true,
                    resolved: None,
                    efforts: Vec::new(),
                    default_effort: None,
                    fast: false,
                });
                models.len() - 1
            }
        };
        let model = &mut models[at];
        model.default |= line.contains("(default)");
        if let Some((_, level)) = level
            && !model.efforts.iter().any(|known| known == level)
        {
            model.efforts.push(level.to_owned());
        }
    }
    for model in &mut models {
        model
            .efforts
            .sort_by_key(|level| EFFORTS.iter().position(|known| known == level));
    }
    models
}

/// Whether `word` reads as the name a model is asked for by: "gemini-4-neon-high", and not
/// "Fetching" or "Gemini".
fn is_model_id(word: &str) -> bool {
    word.len() >= 5
        && word.contains('-')
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
}

struct Found {
    version: Option<String>,
    signed_in: bool,
}

/// Ask a freshly started CLI what it is and whether anyone is signed in, then let it go.
/// `None` if it stopped talking before answering.
async fn ask_about(mut child: Child) -> Option<Found> {
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    let mut answer = async |stdin: &mut ChildStdin, id: u64, method: &str, params: Value| {
        write_line(
            stdin,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )
        .await
        .ok()?;
        while let Some(line) = lines.next_line().await.ok()? {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["id"].as_u64() == Some(id) && message.get("method").is_none() {
                return Some(message);
            }
        }
        None
    };

    let hello = answer(
        &mut stdin,
        1,
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": { "name": "arbor", "title": "Arbor", "version": env!("CARGO_PKG_VERSION") },
        }),
    )
    .await?;
    let version = hello["result"]["agentInfo"]["version"]
        .as_str()
        .map(str::to_owned);
    // There is no asking who is signed in. Listing the conversations it keeps starts nothing,
    // and is refused when nobody is.
    let listed = answer(&mut stdin, 2, "session/list", json!({})).await?;
    let refused = &listed["error"];
    let signed_in = !(refused["code"].as_i64() == Some(-32000)
        || refused["message"]
            .as_str()
            .is_some_and(|why| why.to_lowercase().contains("authentication required")));
    drop(stdin);
    terminate(&mut child).await;
    Some(Found { version, signed_in })
}

/// Open a session with `servers` and send it nothing, until `asked` is done or a short wait
/// for it is over, then close it. Why no session was opened, if none was.
async fn open_idle(
    child: &mut Child,
    servers: Vec<Value>,
    cwd: String,
    asked: Pin<Box<dyn Future<Output = ()> + Send>>,
) -> Result<(), String> {
    let gone = || "Antigravity stopped before it opened a session.".to_owned();
    let mut stdin = child.stdin.take().ok_or_else(gone)?;
    let mut lines = BufReader::new(child.stdout.take().ok_or_else(gone)?).lines();
    let mut answer = async |stdin: &mut ChildStdin, id: u64, method: &str, params: Value| {
        write_line(
            stdin,
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )
        .await
        .ok()?;
        while let Some(line) = lines.next_line().await.ok()? {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["id"].as_u64() == Some(id) && message.get("method").is_none() {
                return Some(message);
            }
        }
        None
    };
    let hello = answer(
        &mut stdin,
        1,
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": { "name": "arbor", "title": "Arbor", "version": env!("CARGO_PKG_VERSION") },
        }),
    )
    .await
    .ok_or_else(gone)?;
    let can = &hello["result"]["agentCapabilities"];
    if ![&can["mcpCapabilities"], &can["mcp_capabilities"]]
        .iter()
        .any(|mcp| mcp["http"].as_bool().unwrap_or(false))
    {
        return Err(
            "This Antigravity CLI does not take tool servers from the application running it. \
             Updating Antigravity should put that right."
                .to_owned(),
        );
    }
    // It asks the servers for their tools before it answers this.
    let opened = answer(
        &mut stdin,
        2,
        "session/new",
        json!({ "cwd": cwd, "mcpServers": servers }),
    )
    .await
    .ok_or_else(gone)?;
    if let Some(why) = opened["error"]["message"].as_str() {
        return Err(format!("Antigravity opened no session: {why}"));
    }
    let _ = timeout(ASK_GRACE, asked).await;
    if let Some(session) = opened["result"]["sessionId"].as_str() {
        let closing = json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/close",
            "params": { "sessionId": session },
        });
        let _ = write_line(&mut stdin, &closing).await;
    }
    Ok(())
}

async fn run(
    mut child: Child,
    mut stdin: ChildStdin,
    mut io: mpsc::UnboundedReceiver<Io>,
    mut commands: mpsc::UnboundedReceiver<AgentCommand>,
    events: mpsc::UnboundedSender<AgentEvent>,
    wire_log: Option<PathBuf>,
    // What the CLI says, and what it only writes down.
    (mut decoder, mut follower): (Decoder, Follower),
) {
    let mut wire_log = match wire_log {
        Some(path) => tokio::fs::File::create(path).await.ok(),
        None => None,
    };
    let mut out = Output::default();
    // What the CLI says on stderr is only shown if the process dies and this is all there is
    // to go on.
    let mut last_errors: VecDeque<String> = VecDeque::new();
    // Whether stopping was this side's idea, as opposed to the CLI going away by itself.
    let mut stopping = false;
    // What the CLI and its servers say in their own words can quote a server's address, key
    // and all.
    let addresses = decoder.addresses().clone();
    let mut follow = tokio::time::interval(FOLLOW_EVERY);
    follow.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    decoder.start(&mut out);
    'session: loop {
        for reply in out.replies.drain(..) {
            if write_line(&mut stdin, &reply).await.is_err() {
                break 'session;
            }
        }
        for event in out.events.drain(..) {
            if events.send(addresses.hide_in(event)).is_err() {
                stopping = true;
                break 'session;
            }
        }
        if out.close {
            stopping = true;
            break 'session;
        }
        tokio::select! {
            message = io.recv() => match message {
                Some(Io::Stdout(line)) => {
                    if let Some(log) = &mut wire_log {
                        let _ = log.write_all(format!("{line}\n").as_bytes()).await;
                    }
                    // Anything but news of the turn may be the turn ending, or a sub-agent
                    // asking leave: what the sub-agents did up to here comes first.
                    if decoder.has_workers() && !line.contains("\"session/update\"") {
                        look(&mut follower, &mut decoder, &mut out);
                    }
                    decoder.line(&line, &mut out);
                }
                Some(Io::Stderr(line)) => remember(&mut last_errors, &line),
                Some(Io::StdoutClosed) | None => break 'session,
            },
            command = commands.recv() => match command {
                // A dropped handle means nobody is listening: stop the agent too.
                Some(AgentCommand::Shutdown) | None => {
                    stopping = true;
                    break 'session;
                }
                Some(command) => decoder.command(command, &mut out),
            },
            _ = follow.tick(), if decoder.has_workers() => {
                look(&mut follower, &mut decoder, &mut out);
            }
        }
    }

    // End of input is how the CLI is asked to finish.
    drop(stdin);
    let code = terminate(&mut child).await;

    while let Ok(Some(message)) = timeout(Duration::from_millis(200), io.recv()).await {
        if let Io::Stderr(line) = message {
            remember(&mut last_errors, &line);
        }
    }
    for event in out.events.drain(..) {
        let _ = events.send(addresses.hide_in(event));
    }
    if !stopping {
        let mut text = "Gemini stopped by itself.".to_owned();
        for line in &last_errors {
            text.push('\n');
            text.push_str(&addresses.hide(line));
        }
        let _ = events.send(AgentEvent::Notice {
            level: NoticeLevel::Error,
            text,
        });
    }
    let _ = events.send(AgentEvent::Exited { code });
}

/// Tell the decoder what its sub-agents have been seen to do since the last look.
fn look(follower: &mut Follower, decoder: &mut Decoder, out: &mut Output) {
    let Some(session) = decoder.session().map(str::to_owned) else {
        return;
    };
    for seen in follower.look(&session, &decoder.unfound_workers()) {
        decoder.seen(seen, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::ToolServer;

    fn args(command: &Command) -> Vec<String> {
        command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn what_is_left_of_a_limit_is_reported_as_what_is_used() {
        // As `agy usage --json` prints it.
        let one = r#"{"status":"SUCCESS","response":"…","command":{"name":"usage","data":{"groups":[
            {"name":"Gemini Models","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining",
              "window":"weekly","remaining_fraction":0.25,"reset_time":"2026-12-09T21:51:33Z"}]}]}}}"#;
        assert_eq!(
            limits_from(one),
            Some(RateLimit {
                status: None,
                windows: vec![RateWindow {
                    name: "seven_day".into(),
                    utilization: Some(0.75),
                    resets_at: Some(1_796_853_093),
                    label: None,
                    group: None,
                }],
            })
        );
        // Several groups of models, each with limits of its own: Gemini's are the provider's,
        // and the others are told apart by their group.
        let several = r#"{"command":{"data":{"groups":[
            {"name":"Gemini Models","buckets":[
              {"id":"gemini-5h","name":"5-Hour Limit Remaining","window":"5h","remaining_fraction":0.875},
              {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.5}]},
            {"name":"Claude and GPT Models","buckets":[
              {"window":"weekly","remaining_fraction":1.0},
              {"id":"other-burst","name":"Burst Limit Remaining","remaining_fraction":0.25}]}]}}}"#;
        /// A limit as these tests compare it: its name, how much is used, its label, its group.
        type Named = (String, Option<f64>, Option<String>, Option<String>);
        let named: Vec<Named> = limits_from(several)
            .unwrap()
            .windows
            .into_iter()
            .map(|window| (window.name, window.utilization, window.label, window.group))
            .collect();
        let others = Some("Claude and GPT Models".to_owned());
        assert_eq!(
            named,
            [
                ("five_hour".to_owned(), Some(0.125), None, None),
                ("seven_day".to_owned(), Some(0.5), None, None),
                (
                    "seven_day_Claude and GPT Models".to_owned(),
                    Some(0.0),
                    None,
                    others.clone()
                ),
                (
                    "other-burst_Claude and GPT Models".to_owned(),
                    Some(0.75),
                    Some("Burst Limit".to_owned()),
                    others
                ),
            ]
        );
        assert_eq!(limits_from("agy: unknown command usage"), None);
    }

    #[test]
    fn a_window_is_as_long_as_its_name_says() {
        for (name, minutes) in [
            ("weekly", Some(10080)),
            ("daily", Some(1440)),
            ("5h", Some(300)),
            ("five_hour", Some(300)),
            ("5-hour", Some(300)),
            ("7_day", Some(10080)),
            ("90m", Some(90)),
            ("gemini-weekly", None),
            ("limit", None),
        ] {
            assert_eq!(minutes_in(name), minutes, "{name}");
        }
    }

    /// Against the real CLI, signed in: `cargo test -p arbor-core --lib -- --ignored idle`.
    #[tokio::test]
    #[ignore = "starts the Antigravity CLI"]
    async fn an_idle_session_asks_every_server_for_its_tools() {
        use crate::agent::Transport;
        use crate::local::served::stub;
        let dir = tempfile::tempdir().unwrap();
        let (folds, _task) = crate::fold::Folds::serve(reqwest::Client::new()).unwrap();
        let mut wrong = stub::at_address(Vec::new());
        wrong.name = "wrong".to_owned();
        wrong.transport = Transport::Http {
            url: "http://127.0.0.1:1/mcp".to_owned(),
            headers: Vec::new(),
        };
        let servers = vec![
            stub::at_address(vec![stub::tool("list_issues", "Lists issues.")]),
            stub::server(dir.path(), "notes", false),
            wrong,
        ];
        let mut given = folds.take("t0ken", servers, dir.path().to_owned(), 0);
        // One the CLI is sent to where nothing listens: it cannot ask.
        let mut blocked = given[0].clone();
        blocked.name = "blocked".to_owned();
        blocked.transport = Transport::Http {
            url: "http://127.0.0.1:1/0/mcp".to_owned(),
            headers: Vec::new(),
        };
        given.push(blocked);
        let began = std::time::Instant::now();
        let opened = Gemini::default()
            .open_unprompted(&given, dir.path(), Box::pin(folds.all_asked("t0ken")))
            .unwrap()
            .await;
        let found = folds.found("t0ken").await;
        println!("{opened:?} after {:?}: {found:?}", began.elapsed());
        assert_eq!(opened, Ok(()));
        assert_eq!(found[0], Some(Ok(vec!["list_issues".to_owned()])));
        assert!(matches!(&found[1], Some(Ok(tools)) if !tools.is_empty()));
        assert!(matches!(&found[2], Some(Err(_))));
    }

    #[test]
    fn a_plain_spec_asks_for_the_protocol_and_nothing_else() {
        let command = Gemini::default().command(&AgentSpec::new("/work"));
        assert_eq!(args(&command), ["acp"]);
        assert_eq!(command.as_std().get_current_dir(), Some("/work".as_ref()));
    }

    #[test]
    fn tool_servers_and_never_asking_are_settings_of_the_process() {
        let spec = AgentSpec {
            tool_servers: vec![ToolServer::own(
                "arbor",
                "http://127.0.0.1:4000/mcp",
                "s3cret-token",
                150,
            )],
            permission_mode: PermissionMode::Bypass,
            ..AgentSpec::new("/work")
        };
        // The token is said over the CLI's input, never on its command line.
        assert_eq!(
            args(&Gemini::default().command(&spec)),
            [
                "acp",
                "--process-per-session",
                "--dangerously-skip-permissions"
            ]
        );
    }

    #[test]
    fn only_the_google_sign_in_is_left_to_the_cli() {
        let removed = |gemini: &Gemini| {
            gemini
                .command(&AgentSpec::new("/work"))
                .as_std()
                .get_envs()
                .filter(|(_, value)| value.is_none())
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            removed(&Gemini::default()),
            ["AGY_ADC_AUTH", "GEMINI_API_KEY"]
        );
        let any = Gemini {
            subscription_only: false,
            ..Gemini::default()
        };
        assert!(removed(&any).is_empty());

        let sign_in = Gemini::default().sign_in().expect("it has one");
        assert_eq!(args(&sign_in.command), ["acp", "--login"]);
        assert!(sign_in.accepts_code);
    }

    #[test]
    fn the_architect_is_told_how_to_start_each_worker() {
        let workers = [Role {
            name: "reviewer".into(),
            description: "Reviews a change.".into(),
            instructions: "You never edit files.".into(),
            model: Some("gemini-4-hydrogen".into()),
            effort: None,
            runs_on: None,
        }];
        let brief = architect_brief(&workers, &[], Some("  Prefer small changes.  ")).unwrap();
        assert!(brief.contains(
            "\n- `reviewer`: Reviews a change.\n  standing instructions: You never edit files.\n"
        ));
        // A worker's model cannot be chosen, so nothing is said of it.
        assert!(!brief.contains("hydrogen"));
        // A worker is still told to say when a task is beyond it, and the architect that it
        // has nothing stronger to hand the task to.
        assert!(
            brief.contains("word for word: \"If a task turns out to be more"),
            "{brief}"
        );
        assert!(
            brief.contains("no more to give one of them here"),
            "{brief}"
        );
        assert!(!brief.contains("Go up a step at a time"), "{brief}");
        assert!(brief.ends_with("\nPrefer small changes."));
        assert_eq!(architect_brief(&[], &[], Some("  ")), None);
    }

    #[test]
    fn models_named_once_per_effort_are_one_model_with_its_efforts() {
        let models = models_from(
            "Fetching available models...\n\
             \n\
             gemini-4-neon-xhigh       Gemini 4 Neon (XHigh)\n\
             gemini-4-neon-low         Gemini 4 Neon (Low)\n\
             gemini-4-neon-high        Gemini 4 Neon (High)\n\
             gemini-4-neon-medium      Gemini 4 Neon (Medium) (default)\n\
             gemini-4-carbon-high      Gemini 4 Carbon (High)\n\
             gemini-pro-orchestrator   Orchestrator (Carbon)\n\
             gemini-3.1-pro-high       Gemini 3.1 Pro (High)\n\
             ...\n",
        );
        let seen: Vec<(&str, &str, Vec<&str>, bool)> = models
            .iter()
            .map(|model| {
                (
                    model.id.as_str(),
                    model.label.as_str(),
                    model.efforts.iter().map(String::as_str).collect(),
                    model.default,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "gemini-4-neon",
                    "Gemini 4 Neon",
                    vec!["low", "medium", "high", "xhigh"],
                    true
                ),
                ("gemini-4-carbon", "Gemini 4 Carbon", vec!["high"], false),
                (
                    "gemini-pro-orchestrator",
                    "Orchestrator (Carbon)",
                    vec![],
                    false
                ),
                ("gemini-3.1-pro", "Gemini 3.1 Pro", vec!["high"], false),
            ]
        );
        assert!(models_from("Error: Please sign in to view available models.\n").is_empty());
    }
}
