//! What a feature's agents used, split by who used it and on which model.
//!
//! A turn's own summary gives one number for everything read, with what was read back from
//! the cache folded into it, and says nothing of the workers. The CLIs keep more. Claude Code
//! logs every request a session made, the architect's in one file and each sub-agent's in its
//! own, each request with its model and its tokens apart: read fresh, written to the cache,
//! read back from it, and written out. Antigravity, which Gemini runs through, writes every
//! conversation down a step to a line, a sub-agent's as a conversation of its own, each of the
//! model's steps with its model and its tokens read fresh, read back from the cache, and
//! written out. Codex writes a session down as a file of its own, with what every request
//! used: read in all, how much of that came back from the cache, and written out. [`read`]
//! adds those up for a feature's sessions, and for the sessions of its workers on another
//! provider than the architect's, each of which is a session of its own there.
//!
//! The CLIs clear their logs away after a while, so what was added up is kept in Arbor's own
//! database, beside the records, and read from there once a log is gone. A log is read again
//! only when it has grown.
//!
//! Where there is no log (a local model's sessions, or one whose log went before it
//! was ever read) all that is known is what the records say: a total per turn, and a total
//! per worker. Those are given as they are, marked as not split.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;

use crate::event::AgentEvent;
use crate::history::Record;

/// What one agent used on one model, over a whole feature.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    /// The worker's id, as its sub-agent was announced with; `None` for the architect.
    pub agent: Option<String>,
    /// What to call it: a few words on what a worker was asked to do.
    pub name: String,
    pub model: Option<String>,
    /// How many requests were made of the model. 0 when that is not known.
    pub requests: u64,
    /// Tokens read that were not in the cache, and not written to it.
    pub input: u64,
    /// Tokens read and written to the cache.
    pub cache_write: u64,
    /// Tokens read back from the cache.
    pub cache_read: u64,
    pub output: u64,
    /// Tokens known only as a total, with no way to tell fresh from cached, or for a worker,
    /// read from written. Nothing here is also counted in the fields above.
    pub unsplit: u64,
    /// What it would have cost at API list prices, where the model's prices are known. On a
    /// subscription this is informational only.
    pub cost_usd: Option<f64>,
    /// That cost by what it was for, and what the cache did to it, where the requests were
    /// logged one by one and priced. `None` where only the whole cost is known.
    pub costs: Option<Costs>,
    /// For a line on a local model: what its tokens would have cost at API list prices on
    /// the frontier model in `instead_of`, which is what it kept off that model.
    pub instead_usd: Option<f64>,
    pub instead_of: Option<String>,
}

/// What requests cost at API list prices, by the kind of token, and what the cache did to
/// that. The four kinds add up to the whole cost.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct Costs {
    /// For what was read fresh.
    pub input: f64,
    /// For what was read and written to the cache.
    pub cache_write: f64,
    /// For what was read back from the cache.
    pub cache_read: f64,
    pub output: f64,
    /// How much less reading back from the cache cost than reading the same fresh.
    pub saved_reading: f64,
    /// How much more writing to the cache cost than reading the same fresh.
    pub extra_writing: f64,
}

impl Costs {
    fn total(&self) -> f64 {
        self.input + self.cache_write + self.cache_read + self.output
    }

    fn add(&mut self, other: &Costs) {
        self.input += other.input;
        self.cache_write += other.cache_write;
        self.cache_read += other.cache_read;
        self.output += other.output;
        self.saved_reading += other.saved_reading;
        self.extra_writing += other.extra_writing;
    }
}

/// What a feature's agents used.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FeatureSpend {
    pub card: u64,
    pub lines: Vec<Line>,
}

/// What the features kept in the database at `db` used: the one named, or all of them.
/// Reads files and waits on the disk, so it is not for calling from an async task directly.
pub fn read(db: &Path, card: Option<u64>) -> Result<Vec<FeatureSpend>, String> {
    read_with(
        db,
        card,
        &Kept {
            claude: claude_logs(),
            codex: codex_sessions(),
            gemini: gemini_notes(),
        },
    )
}

/// Where the CLIs keep what their sessions did.
struct Kept {
    /// Claude Code's logs, a folder for each folder worked in.
    claude: PathBuf,
    /// Codex's sessions, a file each, in folders by the day.
    codex: PathBuf,
    /// Antigravity's conversations, a folder each.
    gemini: Option<PathBuf>,
}

/// How what is kept was added up. One more whenever that changes, such as a price, so that
/// the logs still there are read again.
const READING: i64 = 4;

/// The columns the cost is kept in by its kinds, in the order [`Costs`] has them.
const SPLIT: [&str; 6] = [
    "cost_input",
    "cost_cache_write",
    "cost_cache_read",
    "cost_output",
    "saved_reading",
    "extra_writing",
];

/// Forget what was added up for `card`. Fails quietly where nothing ever was.
pub(crate) fn forget(db: &Connection, card: u64) {
    for table in ["spend", "spend_logs"] {
        let _ = db.execute(
            &format!("DELETE FROM {table} WHERE card = ?1"),
            params![card as i64],
        );
    }
}

/// Where Claude Code keeps its sessions' logs, a folder for each folder worked in.
fn claude_logs() -> PathBuf {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .unwrap_or_default();
            PathBuf::from(home).join(".claude")
        });
    config.join("projects")
}

/// Where Codex keeps its sessions.
fn codex_sessions() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .unwrap_or_default();
            PathBuf::from(home).join(".codex")
        })
        .join("sessions")
}

/// Where Antigravity keeps its conversations unless told otherwise.
fn gemini_notes() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(
        PathBuf::from(home)
            .join(".gemini")
            .join("antigravity-cli")
            .join("brain"),
    )
}

fn read_with(db: &Path, card: Option<u64>, kept: &Kept) -> Result<Vec<FeatureSpend>, String> {
    let text = |error: rusqlite::Error| error.to_string();
    let db = Connection::open(db).map_err(text)?;
    // The application writes to the same file as it works.
    db.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(text)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS spend (
             card        INTEGER NOT NULL,
             session     TEXT    NOT NULL,
             agent       TEXT    NOT NULL,
             model       TEXT    NOT NULL,
             name        TEXT    NOT NULL,
             requests    INTEGER NOT NULL,
             input       INTEGER NOT NULL,
             cache_write INTEGER NOT NULL,
             cache_read  INTEGER NOT NULL,
             output      INTEGER NOT NULL,
             cost        REAL,
             cost_input       REAL,
             cost_cache_write REAL,
             cost_cache_read  REAL,
             cost_output      REAL,
             saved_reading    REAL,
             extra_writing    REAL,
             PRIMARY KEY (card, session, agent, model)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS spend_logs (
             card    INTEGER NOT NULL,
             session TEXT    NOT NULL,
             bytes   INTEGER NOT NULL,
             PRIMARY KEY (card, session)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS spend_about (
             what  TEXT PRIMARY KEY,
             value INTEGER NOT NULL
         ) WITHOUT ROWID;",
    )
    .map_err(text)?;
    // A database from before the cost was kept by its kinds has no columns for them.
    for column in SPLIT {
        let _ = db.execute(&format!("ALTER TABLE spend ADD COLUMN {column} REAL"), []);
    }
    let reading: Option<i64> = db
        .query_row(
            "SELECT value FROM spend_about WHERE what = 'reading'",
            [],
            |row| row.get(0),
        )
        .ok();
    if reading != Some(READING) {
        // No size a log can have: each is read again where it is still there, and what was
        // read of one that is gone is kept as it was.
        db.execute_batch(&format!(
            "UPDATE spend_logs SET bytes = -1;
             INSERT OR REPLACE INTO spend_about (what, value) VALUES ('reading', {READING});"
        ))
        .map_err(text)?;
    }
    let cards = match card {
        Some(card) => vec![card],
        None => {
            let mut select = db
                .prepare("SELECT DISTINCT card FROM records ORDER BY card")
                .map_err(text)?;
            select
                .query_map([], |row| row.get::<_, i64>(0))
                .map_err(text)?
                .filter_map(Result::ok)
                .map(|card| card as u64)
                .collect()
        }
    };
    let index = Logged {
        claude: sessions_logged(&kept.claude),
        codex: codex_logged(&kept.codex),
    };
    cards
        .into_iter()
        .map(|card| of_card(&db, card, &index, kept.gemini.as_deref()).map_err(text))
        .collect()
}

/// The sessions there is a log of, each with where the log is.
struct Logged {
    claude: HashMap<String, PathBuf>,
    codex: HashMap<String, PathBuf>,
}

/// Every session Codex has a file of. A file is named for when it began and for its session,
/// and is in a folder for the day, in one for the month, in one for the year.
fn codex_logged(sessions: &Path) -> HashMap<String, PathBuf> {
    let mut index = HashMap::new();
    let mut folders = vec![(sessions.to_owned(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 3 {
                    folders.push((path, depth + 1));
                }
                continue;
            }
            // The session's id is the end of the name, as long as such ids are.
            if path.extension().is_some_and(|ext| ext == "jsonl")
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
                && stem.starts_with("rollout-")
                && let Some(session) = stem.len().checked_sub(36).and_then(|at| stem.get(at..))
            {
                index.insert(session.to_owned(), path);
            }
        }
    }
    index
}

/// Every session Claude Code has a log of, with where the log is.
fn sessions_logged(logs: &Path) -> HashMap<String, PathBuf> {
    let mut index = HashMap::new();
    for folder in std::fs::read_dir(logs).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(folder.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = file.path();
            if path.extension().is_some_and(|ext| ext == "jsonl")
                && let Some(session) = path.file_stem().and_then(|stem| stem.to_str())
            {
                index.insert(session.to_owned(), path);
            }
        }
    }
    index
}

/// What the records say of one of a feature's sessions: all there is to go on without a log.
#[derive(Debug, Default)]
struct Told {
    session: String,
    model: Option<String>,
    input: u64,
    output: u64,
    cost: f64,
    /// The running cost the session last reported, which its next report includes.
    cost_so_far: f64,
}

#[derive(Debug, Default)]
struct Worker {
    name: String,
    /// The brief it was given.
    task: String,
    model: Option<String>,
    tokens: u64,
    /// Its own session with its provider, for a worker outside the architect's CLI.
    session: Option<String>,
    /// What it said its turns used, where it has a session of its own.
    used: Option<Turns>,
}

/// What a worker's turns used, as it said when each ended.
#[derive(Debug, Default)]
struct Turns {
    input: u64,
    cache_read: u64,
    output: u64,
    /// What its CLI said that cost, where it says.
    cost: Option<f64>,
}

fn told(records: impl Iterator<Item = Record>) -> (Vec<Told>, Vec<(String, Worker)>) {
    let mut sessions: Vec<Told> = Vec::new();
    let mut current = None;
    let mut workers: Vec<(String, Worker)> = Vec::new();
    for record in records {
        let Record::Event(event) = record else {
            continue;
        };
        match event {
            AgentEvent::SessionStarted(info) => {
                let at = sessions
                    .iter()
                    .position(|told| told.session == info.session_id)
                    .unwrap_or_else(|| {
                        sessions.push(Told {
                            session: info.session_id.clone(),
                            ..Told::default()
                        });
                        sessions.len() - 1
                    });
                if info.model.is_some() {
                    sessions[at].model = info.model;
                }
                current = Some(at);
            }
            AgentEvent::TurnFinished(summary) => {
                let at = current.unwrap_or_else(|| {
                    sessions.push(Told::default());
                    sessions.len() - 1
                });
                current = Some(at);
                let told = &mut sessions[at];
                told.input += summary.input_tokens;
                told.output += summary.output_tokens;
                if let Some(cost) = summary.session_cost_usd {
                    // A session picked up again by a new process counts from nothing again.
                    told.cost += if cost >= told.cost_so_far {
                        cost - told.cost_so_far
                    } else {
                        cost
                    };
                    told.cost_so_far = cost;
                }
            }
            AgentEvent::SubagentStarted {
                id,
                title,
                task,
                model,
                ..
            } => {
                if !workers.iter().any(|(known, _)| *known == id) {
                    workers.push((
                        id,
                        Worker {
                            name: title,
                            task: task.unwrap_or_default(),
                            model,
                            tokens: 0,
                            session: None,
                            used: None,
                        },
                    ));
                }
            }
            AgentEvent::SubagentSession { id, session } => {
                if let Some((_, worker)) = workers.iter_mut().find(|(known, _)| *known == id) {
                    worker.session = Some(session);
                }
            }
            AgentEvent::SubagentUsed {
                id,
                input,
                cache_read,
                output,
                cost_usd,
            } => {
                if let Some((_, worker)) = workers.iter_mut().find(|(known, _)| *known == id) {
                    let used = worker.used.get_or_insert_with(Turns::default);
                    used.input += input;
                    used.cache_read += cache_read;
                    used.output += output;
                    if let Some(cost) = cost_usd {
                        *used.cost.get_or_insert(0.0) += cost;
                    }
                }
            }
            AgentEvent::SubagentProgress {
                id, model, tokens, ..
            } => {
                if let Some((_, worker)) = workers.iter_mut().find(|(known, _)| *known == id) {
                    if model.is_some() {
                        worker.model = model;
                    }
                    if let Some(tokens) = tokens {
                        worker.tokens = tokens;
                    }
                }
            }
            _ => {}
        }
    }
    (sessions, workers)
}

/// Whose log it is, which is how it is read.
#[derive(Clone, Copy, PartialEq)]
enum By {
    Claude,
    Codex,
    Gemini,
}

/// A session's log: the architect's file, and each sub-agent's with what is said of it.
struct Log {
    by: By,
    /// Each file with the id its sub-agent was announced with, and what to call it. The
    /// architect's is first, with neither.
    files: Vec<(PathBuf, String, String)>,
    bytes: u64,
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|file| file.len()).unwrap_or(0)
}

fn claude_log(main: &Path) -> Log {
    let mut agents = Vec::new();
    // Sub-agents' files are in a folder named as the session, at some depth.
    let mut folders = vec![main.with_extension("")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if !stem.starts_with("agent-") || path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            let about: Value = std::fs::read_to_string(path.with_extension("meta.json"))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null);
            let said = |key: &str| about[key].as_str().filter(|text| !text.is_empty());
            let id = said("toolUseId").unwrap_or(stem).to_owned();
            let name = said("description")
                .or(said("agentType"))
                .unwrap_or("sub-agent")
                .to_owned();
            agents.push((path, id, name));
        }
    }
    agents.sort();
    let mut files = vec![(main.to_owned(), String::new(), String::new())];
    files.extend(agents);
    Log {
        by: By::Claude,
        bytes: files.iter().map(|(file, ..)| size(file)).sum(),
        files,
    }
}

fn codex_log(file: &Path) -> Log {
    Log {
        by: By::Codex,
        files: vec![(file.to_owned(), String::new(), String::new())],
        bytes: size(file),
    }
}

/// Whether `text` is one plain name in a directory, and no way out of it.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Antigravity's notes of the conversation `session`, if it has any: the conversation's own
/// steps, and those of each sub-agent it started, and of theirs. A sub-agent's conversation
/// opens with the brief it was given, which is how it is known for one of `workers`.
fn gemini_log(brain: &Path, session: &str, workers: &[(String, Worker)]) -> Option<Log> {
    let steps = |conversation: &str| {
        brain
            .join(conversation)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl")
    };
    if !is_name(session) || !steps(session).is_file() {
        return None;
    }
    let mut agents = Vec::new();
    let mut known = HashSet::from([session.to_owned()]);
    let mut open = vec![session.to_owned()];
    while let Some(conversation) = open.pop() {
        let listed = brain
            .join(&conversation)
            .join(".system_generated")
            .join("subagents");
        for entry in std::fs::read_dir(listed).into_iter().flatten().flatten() {
            let path = entry.path();
            let Some(started) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if path.extension().is_none_or(|ext| ext != "json")
                || !is_name(started)
                || !known.insert(started.to_owned())
            {
                continue;
            }
            let file = steps(started);
            let brief = std::fs::File::open(&file)
                .ok()
                .and_then(|file| BufReader::new(file).lines().next()?.ok())
                .and_then(|line| serde_json::from_str::<Value>(&line).ok())
                .and_then(|step| step["content"].as_str().map(str::to_owned))
                .unwrap_or_default();
            let whose = workers.iter().find(|(_, worker)| {
                let task = worker.task.trim();
                !task.is_empty() && brief.contains(task)
            });
            let (id, name) = match whose {
                Some((id, worker)) => (id.clone(), worker.name.clone()),
                None => {
                    let about: Value = std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|text| serde_json::from_str(&text).ok())
                        .unwrap_or(Value::Null);
                    let role = about["subagentDescriptor"]["role"]
                        .as_str()
                        .filter(|role| !role.is_empty())
                        .unwrap_or("sub-agent");
                    (started.to_owned(), role.to_owned())
                }
            };
            agents.push((file, id, name));
            open.push(started.to_owned());
        }
    }
    agents.sort();
    let mut files = vec![(steps(session), String::new(), String::new())];
    files.extend(agents);
    Some(Log {
        by: By::Gemini,
        bytes: files.iter().map(|(file, ..)| size(file)).sum(),
        files,
    })
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Used {
    requests: u64,
    input: u64,
    cache_write: u64,
    cache_read: u64,
    output: u64,
    costs: Option<Costs>,
}

/// Dollars for a million tokens: read fresh, read back from the cache, and written.
struct Price {
    input: f64,
    cache_read: f64,
    output: f64,
    /// Where a long prompt costs more: one of more than so many tokens, counting what is read
    /// from the cache and written to it, with how many times as much reading then costs, and
    /// how many times as much writing out.
    long: Option<(u64, f64, f64)>,
}

/// List prices, as Anthropic's, OpenAI's and Google's pricing pages had them on 6 December
/// 2026. The first name a model's id starts with is its family; the more exact names come
/// first.
const PRICES: &[(&str, Price)] = &[
    ("claude-fable-5-2", price(8.0, 0.20, 40.0)),
    ("claude-mythos-5-2", price(8.0, 0.20, 40.0)),
    ("claude-fable-5-1", price(10.0, 0.25, 50.0)),
    ("claude-mythos-5-1", price(10.0, 0.25, 50.0)),
    ("claude-fable-5", price(10.0, 1.0, 50.0)),
    ("claude-mythos-5", price(10.0, 1.0, 50.0)),
    ("claude-opus-5-5", price(4.0, 0.20, 20.0)),
    ("claude-opus-5", price(5.0, 0.50, 25.0)),
    ("claude-opus-4-1", price(15.0, 1.50, 75.0)),
    ("claude-opus-4-2", price(15.0, 1.50, 75.0)),
    ("claude-opus-4", price(5.0, 0.50, 25.0)),
    ("claude-sonnet-5-5", price(2.0, 0.10, 10.0)),
    ("claude-sonnet-5", price(2.0, 0.20, 10.0)),
    ("claude-sonnet-4", price(3.0, 0.30, 15.0)),
    // Five times as much for a prompt of more than a hundred thousand tokens.
    (
        "claude-haiku-5-5",
        long(price(0.10, 0.01, 0.50), 100_000, 5.0, 5.0),
    ),
    ("claude-haiku-4-5", price(1.0, 0.10, 5.0)),
    // OpenAI's, which Codex runs. Where the page gives no price for reading from the cache,
    // it is the price of reading fresh.
    ("gpt-6.2-astra", openai_long(price(8.0, 0.40, 40.0))),
    ("gpt-6.2-sol", openai_long(price(2.0, 0.10, 10.0))),
    ("gpt-6.1-sol", openai_long(price(2.0, 0.10, 10.0))),
    ("gpt-6.1-terra", openai_long(price(1.0, 0.05, 5.0))),
    ("gpt-6-astra", openai_long(price(10.0, 1.0, 50.0))),
    ("gpt-6-sol", openai_long(price(2.0, 0.20, 10.0))),
    ("gpt-6-luna", openai_long(price(0.10, 0.01, 0.50))),
    ("gpt-5.6-sol", openai_long(price(5.0, 0.50, 30.0))),
    ("gpt-5.6-terra", openai_long(price(2.0, 0.20, 12.0))),
    ("gpt-5.6-luna", openai_long(price(0.20, 0.02, 1.20))),
    ("gpt-5.5-pro", openai_long(price(30.0, 30.0, 180.0))),
    ("gpt-5.5", openai_long(price(5.0, 0.50, 30.0))),
    ("gpt-5.4-pro", openai_long(price(30.0, 30.0, 180.0))),
    ("gpt-5.4-mini", price(0.75, 0.075, 4.50)),
    ("gpt-5.4-nano", price(0.20, 0.02, 1.25)),
    ("gpt-5.4", openai_long(price(2.50, 0.25, 15.0))),
    ("gpt-5.3-codex", price(1.75, 0.175, 14.0)),
    ("gpt-5.2-pro", price(21.0, 21.0, 168.0)),
    ("gpt-5.2", price(1.75, 0.175, 14.0)),
    ("gpt-5.1", price(1.25, 0.125, 10.0)),
    ("gpt-5-mini", price(0.25, 0.025, 2.0)),
    ("gpt-5-nano", price(0.05, 0.005, 0.40)),
    ("gpt-5-pro", price(15.0, 15.0, 120.0)),
    ("gpt-5", price(1.25, 0.125, 10.0)),
    // Google's, which Antigravity runs. The two Flash models cost twice as much from
    // 1 January 2027.
    ("gemini-4-carbon", price(4.0, 0.20, 20.0)),
    ("gemini-4-argon", price(4.0, 0.20, 20.0)),
    ("gemini-4-neon", price(3.0, 0.15, 15.0)),
    ("gemini-4-hydrogen", price(1.50, 0.075, 7.50)),
    ("gemini-3.8-flash", price(0.75, 0.075, 3.75)),
    ("gemini-3.6-flash", price(0.75, 0.075, 3.75)),
    ("gemini-3.5-flash-lite", price(0.30, 0.03, 2.50)),
];

/// The families that can be asked to answer faster, at twice the price.
const FAST: &[&str] = &[
    "claude-fable-5-2",
    "claude-mythos-5-2",
    "claude-opus-5-5",
    "claude-opus-5",
];

const fn price(input: f64, cache_read: f64, output: f64) -> Price {
    Price {
        input,
        cache_read,
        output,
        long: None,
    }
}

const fn long(price: Price, above: u64, reading: f64, output: f64) -> Price {
    Price {
        input: price.input,
        cache_read: price.cache_read,
        output: price.output,
        long: Some((above, reading, output)),
    }
}

/// OpenAI's larger models cost twice as much to read and half as much again to write out,
/// for a prompt of more than 272,000 tokens.
const fn openai_long(price: Price) -> Price {
    long(price, 272_000, 2.0, 1.5)
}

/// Whether `model` is of the family `name`: named so, with or without more after it, but not
/// a later version whose number only begins the same, as 5.6 begins with 5.
fn is_of(model: &str, name: &str) -> bool {
    model
        .strip_prefix(name)
        .is_some_and(|rest| !rest.starts_with(|next: char| next == '.' || next.is_ascii_digit()))
}

/// What one request cost. Writing to Anthropic's cache costs more than reading fresh: a
/// quarter more to keep it five minutes, twice as much to keep it an hour. The others ask
/// nothing more for it.
fn cost(model: &str, usage: &Value) -> Option<Costs> {
    cost_of(model, usage, true)
}

/// What `usage` cost: of one request, or of several added up, of which none is taken for a
/// long one, as how long each was is not known.
fn cost_of(model: &str, usage: &Value, one_request: bool) -> Option<Costs> {
    let (name, price) = PRICES.iter().find(|(name, _)| is_of(model, name))?;
    let count = |value: &Value| value.as_u64().unwrap_or(0) as f64;
    let fresh = count(&usage["input_tokens"]);
    let written = count(&usage["cache_creation_input_tokens"]);
    let read = count(&usage["cache_read_input_tokens"]);
    let hour = count(&usage["cache_creation"]["ephemeral_1h_input_tokens"]).min(written);
    let (mut reading, mut writing_out) = (1.0, 1.0);
    if let Some((above, more_in, more_out)) = price.long
        && one_request
        && fresh + written + read > above as f64
    {
        (reading, writing_out) = (more_in, more_out);
    }
    if usage["speed"] == "fast" && FAST.iter().any(|name| model.starts_with(name)) {
        reading *= 2.0;
        writing_out *= 2.0;
    }
    let fresh_each = price.input * reading / 1_000_000.0;
    let kept = if name.starts_with("claude-") {
        (written - hour) * 1.25 + hour * 2.0
    } else {
        written
    };
    let cache_write = kept * fresh_each;
    let cache_read = read * price.cache_read * reading / 1_000_000.0;
    Some(Costs {
        input: fresh * fresh_each,
        cache_write,
        cache_read,
        output: count(&usage["output_tokens"]) * price.output * writing_out / 1_000_000.0,
        saved_reading: read * fresh_each - cache_read,
        extra_writing: cache_write - written * fresh_each,
    })
}

/// Add what the requests logged in `file` used to `used`, by model. A request is logged once
/// for each block of its reply, and again in a session that carried on from this one, so one
/// already in `seen` is not counted twice.
fn add_up(by: By, file: &Path, seen: &mut HashSet<String>, used: &mut HashMap<String, Used>) {
    match by {
        By::Claude => {}
        By::Codex => return add_up_requests(file, seen, used),
        By::Gemini => return add_up_steps(file, seen, used),
    }
    let Ok(file) = std::fs::File::open(file) else {
        return;
    };
    // The last a request's lines say of it is the whole of it.
    let mut requests: HashMap<String, (String, Value)> = HashMap::new();
    let mut order = Vec::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        // Most of a log is what tools printed. Only a reply says what a request used.
        if !line.contains("\"assistant\"") || !line.contains("\"usage\"") {
            continue;
        }
        let Ok(mut entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if entry["type"] != "assistant" {
            continue;
        }
        let message = &mut entry["message"];
        let (Some(model), Some(id)) = (message["model"].as_str(), message["id"].as_str()) else {
            continue;
        };
        // Words Claude Code put in a reply's place itself, which no model was asked for.
        if model.starts_with('<') || !message["usage"].is_object() {
            continue;
        }
        let (model, id) = (model.to_owned(), id.to_owned());
        if !requests.contains_key(&id) {
            order.push(id.clone());
        }
        requests.insert(id, (model, message["usage"].take()));
    }
    for id in order {
        let Some((model, usage)) = requests.remove(&id) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let count = |key: &str| usage[key].as_u64().unwrap_or(0);
        let dollars = cost(&model, &usage);
        let sum = used.entry(model).or_default();
        sum.requests += 1;
        sum.input += count("input_tokens");
        sum.cache_write += count("cache_creation_input_tokens");
        sum.cache_read += count("cache_read_input_tokens");
        sum.output += count("output_tokens");
        if let Some(dollars) = dollars {
            sum.costs.get_or_insert_with(Costs::default).add(&dollars);
        }
    }
}

/// Add what the requests of a Codex session used to `used`, by model. Each request is written
/// down with what it used, under the turn it was made in, which says the model. An older
/// Codex wrote only a running count after each, which is read where there is nothing else.
fn add_up_requests(path: &Path, seen: &mut HashSet<String>, used: &mut HashMap<String, Used>) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut model = String::new();
    // Each with something to know it by, its model, and what it used.
    let mut requests: Vec<(String, String, Value)> = Vec::new();
    let mut counted: Vec<(String, String, Value)> = Vec::new();
    let mut total = None;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        // Most of a session's file is what was said and what tools printed.
        if ![
            "\"turn_context\"",
            "\"token_usage_record\"",
            "\"token_count\"",
        ]
        .iter()
        .any(|kind| line.contains(kind))
        {
            continue;
        }
        let Ok(mut entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let kind = entry["type"].as_str().unwrap_or_default().to_owned();
        let said = &mut entry["payload"];
        match kind.as_str() {
            "turn_context" => {
                if let Some(now) = said["model"].as_str() {
                    model = now.to_owned();
                }
            }
            "token_usage_record" if said["usage"].is_object() => {
                let id = match said["response_id"].as_str() {
                    Some(id) => id.to_owned(),
                    None => format!("{}#{}", path.display(), requests.len()),
                };
                requests.push((id, model.clone(), said["usage"].take()));
            }
            "event_msg" if said["type"] == "token_count" => {
                let info = &mut said["info"];
                let so_far = info["total_token_usage"]["total_tokens"].as_u64();
                // The count is given again when only the limits have changed.
                if !info["last_token_usage"].is_object() || so_far == total {
                    continue;
                }
                total = so_far;
                let id = format!("{}#{}", path.display(), counted.len());
                counted.push((id, model.clone(), info["last_token_usage"].take()));
            }
            _ => {}
        }
    }
    if requests.is_empty() {
        requests = counted;
    }
    for (id, model, usage) in requests {
        if !seen.insert(id) {
            continue;
        }
        let count = |key: &str| usage[key].as_u64().unwrap_or(0);
        // What was read is given whole, with what the cache had of it counted in.
        let (cache_read, cache_write) = (
            count("cached_input_tokens"),
            count("cache_write_input_tokens"),
        );
        let input = count("input_tokens").saturating_sub(cache_read + cache_write);
        let output = count("output_tokens");
        let dollars = cost(
            &model,
            &serde_json::json!({
                "input_tokens": input,
                "cache_creation_input_tokens": cache_write,
                "cache_read_input_tokens": cache_read,
                "output_tokens": output,
            }),
        );
        let sum = used.entry(model).or_default();
        sum.requests += 1;
        sum.input += input;
        sum.cache_write += cache_write;
        sum.cache_read += cache_read;
        sum.output += output;
        if let Some(dollars) = dollars {
            sum.costs.get_or_insert_with(Costs::default).add(&dollars);
        }
    }
}

/// Add what the model's steps in an Antigravity conversation used to `used`, by model. A step
/// that was written down again is counted as it was last written.
fn add_up_steps(path: &Path, seen: &mut HashSet<String>, used: &mut HashMap<String, Used>) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut steps: HashMap<u64, Value> = HashMap::new();
    let mut order = Vec::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if !line.contains("PLANNER_RESPONSE") {
            continue;
        }
        let Ok(step) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let (Some(index), true) = (
            step["step_index"].as_u64(),
            step["type"] == "PLANNER_RESPONSE" && step["model"].is_string(),
        ) else {
            continue;
        };
        if steps.insert(index, step).is_none() {
            order.push(index);
        }
    }
    for index in order {
        let Some(step) = steps.remove(&index) else {
            continue;
        };
        if !seen.insert(format!("{}#{index}", path.display())) {
            continue;
        }
        let count = |key: &str| step[key].as_u64().unwrap_or(0);
        let model = step["model"].as_str().unwrap_or_default().to_owned();
        let (input, cache_read, output) = (
            count("input_tokens"),
            count("cache_read_tokens"),
            count("output_tokens"),
        );
        let dollars = cost(
            &model,
            &serde_json::json!({
                "input_tokens": input,
                "cache_read_input_tokens": cache_read,
                "output_tokens": output,
            }),
        );
        let sum = used.entry(model).or_default();
        sum.requests += 1;
        sum.input += input;
        sum.cache_read += cache_read;
        sum.output += output;
        if let Some(dollars) = dollars {
            sum.costs.get_or_insert_with(Costs::default).add(&dollars);
        }
    }
}

fn of_card(
    db: &Connection,
    card: u64,
    index: &Logged,
    gemini: Option<&Path>,
) -> rusqlite::Result<FeatureSpend> {
    // Only the few kinds of record that say what was used, of the many there are.
    let records: Vec<Record> = {
        let mut select = db.prepare_cached(
            "SELECT record FROM records WHERE card = ?1 AND (
                 record LIKE '{\"event\":{\"SessionStarted\"%'
                 OR record LIKE '{\"event\":{\"TurnFinished\"%'
                 OR record LIKE '{\"event\":{\"SubagentStarted\"%'
                 OR record LIKE '{\"event\":{\"SubagentProgress\"%'
                 OR record LIKE '{\"event\":{\"SubagentSession\"%'
                 OR record LIKE '{\"event\":{\"SubagentUsed\"%')
             ORDER BY seq",
        )?;
        let rows = select.query_map(params![card as i64], |row| row.get::<_, String>(0))?;
        rows.filter_map(Result::ok)
            .filter_map(|text| serde_json::from_str(&text).ok())
            .collect()
    };
    let (sessions, workers) = told(records.into_iter());

    let log_of = |session: &str| {
        if let Some(main) = index.claude.get(session) {
            Some(claude_log(main))
        } else if let Some(file) = index.codex.get(session) {
            Some(codex_log(file))
        } else {
            gemini_log(gemini?, session, &workers)
        }
    };
    let mut logs: Vec<(&str, Log)> = sessions
        .iter()
        .filter_map(|told| Some((told.session.as_str(), log_of(&told.session)?)))
        .collect();
    // A worker outside the architect's CLI has a session of its own with its provider, and
    // all that was used in it, by it and by any helper of its own, is the worker's.
    for (id, worker) in &workers {
        let Some(session) = worker.session.as_deref() else {
            continue;
        };
        if logs.iter().any(|(known, _)| *known == session) {
            continue;
        }
        if let Some(mut log) = log_of(session) {
            for (_, whose, name) in &mut log.files {
                (*whose, *name) = (id.clone(), worker.name.clone());
            }
            logs.push((session, log));
        }
    }
    let read_before: HashMap<String, u64> = {
        let mut select =
            db.prepare_cached("SELECT session, bytes FROM spend_logs WHERE card = ?1")?;
        let rows = select.query_map(params![card as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
        })?;
        rows.filter_map(Result::ok).collect()
    };
    // One log that grew means reading them all again: a request is counted in the first
    // session that logged it, which only reading them in order can tell.
    if logs
        .iter()
        .any(|(session, log)| read_before.get(*session) != Some(&log.bytes))
    {
        let all = db.unchecked_transaction()?;
        let mut seen = HashSet::new();
        for (session, log) in &logs {
            all.execute(
                "DELETE FROM spend WHERE card = ?1 AND session = ?2",
                params![card as i64, session],
            )?;
            // Two files can be of one sub-agent, when it was sent back to carry on.
            let mut by_agent: Vec<(&str, &str, HashMap<String, Used>)> = Vec::new();
            for (file, id, name) in &log.files {
                let (id, name) = (id.as_str(), name.as_str());
                let at = by_agent
                    .iter()
                    .position(|(known, ..)| *known == id)
                    .unwrap_or_else(|| {
                        by_agent.push((id, name, HashMap::new()));
                        by_agent.len() - 1
                    });
                add_up(log.by, file, &mut seen, &mut by_agent[at].2);
            }
            for (id, name, used) in by_agent {
                for (model, used) in used {
                    all.execute(
                        "INSERT INTO spend (card, session, agent, model, name, requests, input,
                                            cache_write, cache_read, output, cost,
                                            cost_input, cost_cache_write, cost_cache_read,
                                            cost_output, saved_reading, extra_writing)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                                 ?12, ?13, ?14, ?15, ?16, ?17)",
                        params![
                            card as i64,
                            session,
                            id,
                            model,
                            name,
                            used.requests as i64,
                            used.input as i64,
                            used.cache_write as i64,
                            used.cache_read as i64,
                            used.output as i64,
                            used.costs.map(|costs| costs.total()),
                            used.costs.map(|costs| costs.input),
                            used.costs.map(|costs| costs.cache_write),
                            used.costs.map(|costs| costs.cache_read),
                            used.costs.map(|costs| costs.output),
                            used.costs.map(|costs| costs.saved_reading),
                            used.costs.map(|costs| costs.extra_writing),
                        ],
                    )?;
                }
            }
            all.execute(
                "INSERT OR REPLACE INTO spend_logs (card, session, bytes) VALUES (?1, ?2, ?3)",
                params![card as i64, session, log.bytes as i64],
            )?;
        }
        all.commit()?;
    }

    // What the logs said, now or when they were last there, an agent's sessions as one.
    let mut lines: Vec<Line> = Vec::new();
    {
        let mut select = db.prepare_cached(
            "SELECT agent, model, name, requests, input, cache_write, cache_read, output, cost,
                    cost_input, cost_cache_write, cost_cache_read, cost_output, saved_reading,
                    extra_writing
             FROM spend WHERE card = ?1 ORDER BY session, agent, model",
        )?;
        let mut rows = select.query(params![card as i64])?;
        while let Some(row) = rows.next()? {
            let agent = Some(row.get::<_, String>(0)?).filter(|id| !id.is_empty());
            let model = Some(row.get::<_, String>(1)?);
            let count = |at: usize| row.get::<_, i64>(at).map(|count| count as u64);
            let cost: Option<f64> = row.get(8)?;
            let at = lines
                .iter()
                .position(|line| line.agent == agent && line.model == model)
                .unwrap_or_else(|| {
                    lines.push(Line {
                        name: match &agent {
                            Some(_) => row.get(2).unwrap_or_default(),
                            None => "Architect".to_owned(),
                        },
                        agent,
                        model,
                        requests: 0,
                        input: 0,
                        cache_write: 0,
                        cache_read: 0,
                        output: 0,
                        unsplit: 0,
                        cost_usd: None,
                        costs: None,
                        instead_usd: None,
                        instead_of: None,
                    });
                    lines.len() - 1
                });
            let line = &mut lines[at];
            line.requests += count(3)?;
            line.input += count(4)?;
            line.cache_write += count(5)?;
            line.cache_read += count(6)?;
            line.output += count(7)?;
            if let Some(cost) = cost {
                *line.cost_usd.get_or_insert(0.0) += cost;
            }
            // Kept by its kinds only since that was added up; all six or none.
            let kind = |at: usize| row.get::<_, Option<f64>>(at);
            if let (Some(input), Some(cache_write), Some(cache_read), Some(output)) =
                (kind(9)?, kind(10)?, kind(11)?, kind(12)?)
            {
                line.costs.get_or_insert_with(Costs::default).add(&Costs {
                    input,
                    cache_write,
                    cache_read,
                    output,
                    saved_reading: kind(13)?.unwrap_or(0.0),
                    extra_writing: kind(14)?.unwrap_or(0.0),
                });
            }
        }
    }

    // And what only the records know of. The names the person saw are the records' own.
    let logged: HashSet<&str> = logs
        .iter()
        .map(|(session, _)| *session)
        .chain(read_before.keys().map(String::as_str))
        .collect();
    for told in &sessions {
        if logged.contains(told.session.as_str()) || told.input + told.output == 0 {
            continue;
        }
        lines.push(Line {
            agent: None,
            name: "Architect".to_owned(),
            model: told.model.clone(),
            requests: 0,
            input: 0,
            cache_write: 0,
            cache_read: 0,
            output: told.output,
            unsplit: told.input,
            cost_usd: Some(told.cost).filter(|cost| *cost > 0.0),
            costs: None,
            instead_usd: None,
            instead_of: None,
        });
    }
    for (id, worker) in workers {
        if let Some(line) = lines
            .iter_mut()
            .find(|line| line.agent.as_deref() == Some(&id))
        {
            if !worker.name.is_empty() {
                line.name = worker.name;
            }
            continue;
        }
        if let Some(used) = worker.used.filter(|used| used.input + used.output > 0) {
            // Priced here unless its CLI priced it, which knows more of what it read.
            let costs = match (used.cost, &worker.model) {
                (None, Some(model)) => cost_of(
                    model,
                    &serde_json::json!({
                        "input_tokens": used.input,
                        "cache_read_input_tokens": used.cache_read,
                        "output_tokens": used.output,
                    }),
                    false,
                ),
                _ => None,
            };
            lines.push(Line {
                agent: Some(id),
                name: worker.name,
                model: worker.model,
                requests: 0,
                input: used.input,
                cache_write: 0,
                cache_read: used.cache_read,
                output: used.output,
                unsplit: 0,
                cost_usd: used.cost.or(costs.map(|costs| costs.total())),
                costs,
                instead_usd: None,
                instead_of: None,
            });
        } else if worker.tokens > 0 {
            lines.push(Line {
                agent: Some(id),
                name: worker.name,
                model: worker.model,
                requests: 0,
                input: 0,
                cache_write: 0,
                cache_read: 0,
                output: 0,
                unsplit: worker.tokens,
                cost_usd: None,
                costs: None,
                instead_usd: None,
                instead_of: None,
            });
        }
    }
    price_local(db, &mut lines)?;
    Ok(FeatureSpend { card, lines })
}

/// What marks a model as a local one: how a local lead and a local worker name theirs.
const LOCAL: &str = " (local)";

/// Say of each line on a local model what its tokens would have cost on a frontier model:
/// the one the feature's architect used most, failing that the one its workers did, failing
/// that the one used most over every feature. All that was read is priced as read fresh, as
/// is a total that is not split, so where much was written out the true figure is higher,
/// and where a frontier model would have read from its cache it is lower.
fn price_local(db: &Connection, lines: &mut [Line]) -> rusqlite::Result<()> {
    let is_local = |line: &Line| {
        line.model
            .as_deref()
            .is_some_and(|model| model.ends_with(LOCAL))
    };
    if !lines.iter().any(is_local) {
        return Ok(());
    }
    let tokens =
        |line: &Line| line.input + line.cache_write + line.cache_read + line.output + line.unsplit;
    let priced = |model: &str| PRICES.iter().any(|(name, _)| is_of(model, name));
    let most = |architect: bool| {
        lines
            .iter()
            .filter(|line| line.agent.is_none() == architect)
            .filter(|line| line.model.as_deref().is_some_and(priced))
            .max_by_key(|line| tokens(line))
            .and_then(|line| line.model.clone())
    };
    let mut instead = most(true).or_else(|| most(false));
    if instead.is_none() {
        let mut select = db.prepare_cached(
            "SELECT model FROM spend GROUP BY model
             ORDER BY SUM(input + cache_write + cache_read + output) DESC",
        )?;
        let models = select.query_map([], |row| row.get::<_, String>(0))?;
        instead = models.filter_map(Result::ok).find(|model| priced(model));
    }
    let Some(instead) = instead else {
        return Ok(());
    };
    for line in lines.iter_mut().filter(|line| is_local(line)) {
        let usage = serde_json::json!({
            "input_tokens": line.input + line.unsplit,
            "output_tokens": line.output,
        });
        line.instead_usd = cost_of(&instead, &usage, false).map(|costs| costs.total());
        line.instead_of = Some(instead.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Auth, SessionInfo, TurnOutcome, TurnSummary};
    use crate::history::History;
    use serde_json::json;

    fn started(session: &str, model: &str) -> Record {
        Record::Event(AgentEvent::SessionStarted(SessionInfo {
            session_id: session.into(),
            model: Some(model.into()),
            cwd: None,
            permission_mode: None,
            auth: Auth::Login,
            provider_version: None,
        }))
    }

    fn turn(input: u64, output: u64, cost: Option<f64>) -> Record {
        Record::Event(AgentEvent::TurnFinished(TurnSummary {
            outcome: TurnOutcome::Completed,
            duration_ms: None,
            session_cost_usd: cost,
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: 0,
        }))
    }

    fn reply(id: &str, model: &str, usage: [u64; 4]) -> String {
        json!({
            "type": "assistant",
            "message": { "id": id, "model": model, "usage": {
                "input_tokens": usage[0],
                "cache_creation_input_tokens": usage[1],
                "cache_read_input_tokens": usage[2],
                "output_tokens": usage[3],
            }},
        })
        .to_string()
    }

    fn kept(claude: &Path) -> Kept {
        Kept {
            claude: claude.to_owned(),
            codex: claude.with_file_name("codex-sessions"),
            gemini: None,
        }
    }

    fn write(path: &Path, lines: &[String]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, lines.join("\n")).unwrap();
    }

    #[test]
    fn a_logged_session_is_split_by_agent_and_model_and_outlives_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let logs = dir.path().join("projects");
        let mut history = History::open(&db).unwrap();
        history
            .append(
                7,
                &[
                    started("s1", "claude-fable-5-2"),
                    Record::Event(AgentEvent::SubagentStarted {
                        id: "toolu_1".into(),
                        parent: None,
                        role: Some("explorer".into()),
                        title: "Find the decoder".into(),
                        task: None,
                        model: None,
                    }),
                    turn(999, 99, Some(1.0)),
                ],
                0,
            )
            .unwrap();
        let main = logs.join("-some-folder/s1.jsonl");
        write(
            &main,
            &[
                // The same request, logged once for each block of its reply.
                reply("m1", "claude-fable-5-2", [2, 100, 1000, 10]),
                reply("m1", "claude-fable-5-2", [2, 100, 1000, 50]),
                reply("m2", "claude-fable-5-2", [1, 0, 2000, 5]),
                json!({"type": "assistant", "message": {"id": "x", "model": "<synthetic>", "usage": {"input_tokens": 9}}}).to_string(),
                json!({"type": "user", "message": {"content": "\"assistant\" \"usage\""}}).to_string(),
            ],
        );
        let agent = logs.join("-some-folder/s1/subagents/agent-abc.jsonl");
        write(&agent, &[reply("m3", "claude-haiku-5-5", [10, 0, 0, 20])]);
        std::fs::write(
            agent.with_extension("meta.json"),
            json!({"toolUseId": "toolu_1", "description": "from the log"}).to_string(),
        )
        .unwrap();

        let spend = read_with(&db, Some(7), &kept(&logs)).unwrap();
        assert_eq!(spend.len(), 1);
        let lines = &spend[0].lines;
        assert_eq!(lines.len(), 2, "{lines:?}");
        let architect = &lines[0];
        assert_eq!(architect.agent, None);
        assert_eq!(architect.model.as_deref(), Some("claude-fable-5-2"));
        assert_eq!(
            (
                architect.requests,
                architect.input,
                architect.cache_write,
                architect.cache_read,
                architect.output,
                architect.unsplit
            ),
            (2, 3, 100, 3000, 55, 0)
        );
        let dollars = (3.0 * 8.0 + 100.0 * 10.0 + 3000.0 * 0.2 + 55.0 * 40.0) / 1e6;
        assert!((architect.cost_usd.unwrap() - dollars).abs() < 1e-12);
        // The cost by its kinds, and the cache's part in it: 3,000 tokens read back at 0.20
        // and not 8.00 the million, 100 written at a quarter more than reading them fresh.
        let costs = architect.costs.unwrap();
        for (kind, dollars) in [
            (costs.input, 3.0 * 8.0),
            (costs.cache_write, 100.0 * 10.0),
            (costs.cache_read, 3000.0 * 0.2),
            (costs.output, 55.0 * 40.0),
            (costs.saved_reading, 3000.0 * 7.8),
            (costs.extra_writing, 100.0 * 2.0),
        ] {
            assert!((kind - dollars / 1e6).abs() < 1e-12);
        }
        let worker = &lines[1];
        assert_eq!(worker.agent.as_deref(), Some("toolu_1"));
        assert_eq!(worker.name, "Find the decoder");
        assert_eq!(worker.model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!((worker.requests, worker.input, worker.output), (1, 10, 20));

        // Claude Code clears the log away; what was read of it is still known.
        std::fs::remove_dir_all(&logs).unwrap();
        assert_eq!(read_with(&db, None, &kept(&logs)).unwrap(), spend);

        history.forget(7);
        assert!(
            read_with(&db, Some(7), &kept(&logs)).unwrap()[0]
                .lines
                .is_empty()
        );
    }

    #[test]
    fn a_session_with_no_log_is_given_as_the_records_have_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let mut history = History::open(&db).unwrap();
        history
            .append(
                3,
                &[
                    started("codex-1", "gpt-6-luna"),
                    turn(1000, 10, Some(0.5)),
                    turn(500, 5, Some(0.75)),
                    // Picked up again by a new process, which counts its cost from nothing.
                    started("codex-1", "gpt-6-luna"),
                    turn(100, 1, Some(0.25)),
                    Record::Event(AgentEvent::SubagentStarted {
                        id: "w1".into(),
                        parent: None,
                        role: None,
                        title: "reviewer".into(),
                        task: None,
                        model: Some("gemini-4-hydrogen".into()),
                    }),
                    Record::Event(AgentEvent::SubagentProgress {
                        id: "w1".into(),
                        activity: None,
                        model: None,
                        tokens: Some(4000),
                        tool_uses: None,
                    }),
                ],
                0,
            )
            .unwrap();
        let spend = read_with(&db, Some(3), &kept(&dir.path().join("none"))).unwrap();
        let lines = &spend[0].lines;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(
            (lines[0].unsplit, lines[0].output, lines[0].cost_usd),
            (1600, 16, Some(1.0))
        );
        assert_eq!(lines[0].model.as_deref(), Some("gpt-6-luna"));
        assert_eq!(
            (lines[1].name.as_str(), lines[1].unsplit, lines[1].cost_usd),
            ("reviewer", 4000, None)
        );
    }

    #[test]
    fn a_request_carried_into_a_later_session_is_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let logs = dir.path().join("projects");
        let mut history = History::open(&db).unwrap();
        history
            .append(
                1,
                &[
                    started("a", "claude-opus-5-5"),
                    started("b", "claude-opus-5-5"),
                ],
                0,
            )
            .unwrap();
        write(
            &logs.join("p/a.jsonl"),
            &[reply("m1", "claude-opus-5-5", [1, 0, 0, 1])],
        );
        write(
            &logs.join("p/b.jsonl"),
            &[
                reply("m1", "claude-opus-5-5", [1, 0, 0, 1]),
                reply("m2", "claude-opus-5-5", [1, 0, 0, 1]),
            ],
        );
        let spend = read_with(&db, Some(1), &kept(&logs)).unwrap();
        assert_eq!(spend[0].lines.len(), 1);
        assert_eq!(spend[0].lines[0].requests, 2);
        // Reading again changes nothing.
        assert_eq!(read_with(&db, Some(1), &kept(&logs)).unwrap(), spend);
    }

    #[test]
    fn a_gemini_session_is_split_by_its_conversations_and_its_workers_known_by_their_briefs() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let brain = dir.path().join("brain");
        let mut history = History::open(&db).unwrap();
        history
            .append(
                5,
                &[
                    started("conv-1", "gemini-4-hydrogen"),
                    Record::Event(AgentEvent::SubagentStarted {
                        id: "call-9".into(),
                        parent: None,
                        role: None,
                        title: "explorer".into(),
                        task: Some("List the files".into()),
                        model: None,
                    }),
                    // What the records know of the worker, which the log says better.
                    Record::Event(AgentEvent::SubagentProgress {
                        id: "call-9".into(),
                        activity: None,
                        model: None,
                        tokens: Some(12_000),
                        tool_uses: None,
                    }),
                    turn(40, 7, None),
                ],
                0,
            )
            .unwrap();
        let step = |index: u64, model: &str, used: [u64; 3]| {
            json!({ "step_index": index, "source": "MODEL", "type": "PLANNER_RESPONSE",
                    "status": "DONE", "model": model, "input_tokens": used[0],
                    "cache_read_tokens": used[1], "output_tokens": used[2] })
            .to_string()
        };
        let steps = |conversation: &str| {
            brain
                .join(conversation)
                .join(".system_generated/logs/transcript.jsonl")
        };
        write(
            &steps("conv-1"),
            &[
                json!({"step_index": 0, "type": "USER_INPUT", "content": "PLANNER_RESPONSE"})
                    .to_string(),
                step(1, "gemini-4-hydrogen-high", [1000, 0, 100]),
                step(3, "gemini-4-hydrogen-high", [300, 900, 40]),
            ],
        );
        write(
            &brain.join("conv-1/.system_generated/subagents/conv-2.json"),
            &[json!({"conversationId": "conv-2", "subagentDescriptor": {"role": "Explorer Worker"}}).to_string()],
        );
        write(
            &steps("conv-2"),
            &[
                json!({"step_index": 0, "type": "SYSTEM_MESSAGE", "content": "explorer\nList the files\nand so on"}).to_string(),
                step(1, "claude-sonnet-5-5", [500, 2000, 50]),
            ],
        );
        let kept = Kept {
            claude: dir.path().join("none"),
            codex: dir.path().join("none"),
            gemini: Some(brain),
        };
        let spend = read_with(&db, Some(5), &kept).unwrap();
        let lines = &spend[0].lines;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].agent, None);
        assert_eq!(lines[0].model.as_deref(), Some("gemini-4-hydrogen-high"));
        assert_eq!(
            (
                lines[0].requests,
                lines[0].input,
                lines[0].cache_read,
                lines[0].output,
                lines[0].unsplit,
                lines[0].cost_usd
            ),
            (2, 1300, 900, 140, 0, Some(0.0030675))
        );
        assert_eq!(lines[1].agent.as_deref(), Some("call-9"));
        assert_eq!(lines[1].name, "explorer");
        assert_eq!(
            (
                lines[1].input,
                lines[1].cache_read,
                lines[1].output,
                lines[1].unsplit
            ),
            (500, 2000, 50, 0)
        );
        let dollars = (500.0 * 2.0 + 2000.0 * 0.10 + 50.0 * 10.0) / 1e6;
        assert!((lines[1].cost_usd.unwrap() - dollars).abs() < 1e-12);
    }

    #[test]
    fn a_long_prompt_and_a_fast_answer_cost_more_where_the_price_list_says_so() {
        let usage = |read: u64, speed: &str| {
            json!({ "input_tokens": 0, "cache_read_input_tokens": read, "output_tokens": 0,
                    "speed": speed })
        };
        let near =
            |cost: Option<Costs>, dollars: f64| (cost.unwrap().total() - dollars).abs() < 1e-12;
        assert!(near(
            cost("claude-haiku-5-5", &usage(100_000, "standard")),
            0.001
        ));
        assert!(near(
            cost("claude-haiku-5-5", &usage(200_000, "standard")),
            0.01
        ));
        assert!(near(
            cost("claude-fable-5-2", &usage(1_000_000, "fast")),
            0.40
        ));
        assert!(near(
            cost("claude-fable-5-1", &usage(1_000_000, "fast")),
            0.25
        ));
        // OpenAI's long prompts cost twice as much to read, and its cache nothing to write to.
        assert!(near(
            cost("gpt-6-luna", &usage(1_000_000, "standard")),
            0.02
        ));
        assert!(near(
            cost(
                "gpt-6-luna",
                &json!({ "input_tokens": 0, "cache_creation_input_tokens": 100_000 })
            ),
            0.01
        ));
        assert!(near(
            cost("gemini-4-hydrogen-high", &usage(1_000_000, "standard")),
            0.075
        ));
        // A model is not of a family whose number its own only begins with.
        assert_eq!(cost("gpt-5.9-sol", &usage(1, "standard")), None);
        assert_eq!(cost("gpt-reserve", &usage(1, "standard")), None);
        assert!(cost("gpt-5-2026-01-01", &usage(1, "standard")).is_some());
        assert!(cost("claude-fable-5-2[1m]", &usage(1, "standard")).is_some());
    }

    #[test]
    fn an_outside_worker_whose_session_is_not_kept_is_split_and_priced_by_what_it_said() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let mut history = History::open(&db).unwrap();
        let worker = |id: &str, model: &str| {
            Record::Event(AgentEvent::SubagentStarted {
                id: id.into(),
                parent: None,
                role: None,
                title: id.into(),
                task: None,
                model: Some(model.into()),
            })
        };
        let used = |id: &str, cost_usd: Option<f64>| {
            Record::Event(AgentEvent::SubagentUsed {
                id: id.into(),
                input: 400_000,
                cache_read: 600_000,
                output: 10_000,
                cost_usd,
            })
        };
        history
            .append(
                4,
                &[
                    worker("outside-1", "gpt-6-luna"),
                    used("outside-1", None),
                    used("outside-1", None),
                    worker("outside-2", "claude-sonnet-5-5"),
                    used("outside-2", Some(1.5)),
                    worker("outside-3", "gpt-reserve"),
                    used("outside-3", None),
                ],
                0,
            )
            .unwrap();
        let spend = read_with(&db, Some(4), &kept(&dir.path().join("none"))).unwrap();
        let lines = &spend[0].lines;
        assert_eq!(lines.len(), 3, "{lines:?}");
        // 800k fresh at $0.10, 1.2M from the cache at $0.01, 20k out at $0.50, and none of
        // it at the price of a long prompt, as the turns were of many requests.
        assert_eq!(
            (lines[0].input, lines[0].cache_read, lines[0].output),
            (800_000, 1_200_000, 20_000)
        );
        assert!(
            (lines[0].cost_usd.unwrap() - 0.102).abs() < 1e-9,
            "{lines:?}"
        );
        assert!((lines[0].costs.unwrap().saved_reading - 0.108).abs() < 1e-9);
        // Its CLI's own price stands, and is not split.
        assert_eq!((lines[1].cost_usd, lines[1].costs), (Some(1.5), None));
        assert_eq!((lines[2].input, lines[2].cost_usd), (400_000, None));
    }

    fn request(id: &str, usage: [u64; 3]) -> String {
        json!({
            "type": "token_usage_record",
            "payload": { "response_id": id, "usage": {
                "input_tokens": usage[0],
                "cached_input_tokens": usage[1],
                "output_tokens": usage[2],
            }},
        })
        .to_string()
    }

    fn turn_on(model: &str) -> String {
        json!({ "type": "turn_context", "payload": { "model": model } }).to_string()
    }

    #[test]
    fn codex_sessions_are_split_and_priced_the_architects_and_an_outside_workers() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let kept = kept(&dir.path().join("projects"));
        let day = kept.codex.join("2026").join("12").join("03");
        let lead = "01a23e1c-1cdd-7c70-82fd-25d2fdcb7574";
        let helper = "01a23e1c-0000-7c70-82fd-25d2fdcb7574";
        write(
            &day.join(format!("rollout-2026-12-03T14-52-39-{lead}.jsonl")),
            &[
                turn_on("gpt-6-luna"),
                request("r1", [1_000_000, 0, 100_000]),
                // Said again, as a session picked up again says what it had.
                request("r1", [1_000_000, 0, 100_000]),
                turn_on("gpt-6-sol"),
                request("r2", [200_000, 150_000, 1_000]),
            ],
        );
        // An older Codex, which kept only a running count.
        let count = |last: u64, total: u64| {
            json!({ "type": "event_msg", "payload": { "type": "token_count", "info": {
                "total_token_usage": { "total_tokens": total },
                "last_token_usage": { "input_tokens": last, "cached_input_tokens": 0,
                                      "output_tokens": 0 },
            }}})
            .to_string()
        };
        write(
            &day.join(format!("rollout-2026-12-03T14-53-00-{helper}.jsonl")),
            &[
                turn_on("gpt-6-luna"),
                count(1_000_000, 1_000_000),
                count(1_000_000, 1_000_000),
                count(2_000_000, 3_000_000),
            ],
        );
        let mut history = History::open(&db).unwrap();
        history
            .append(
                9,
                &[
                    started(lead, "gpt-6-luna"),
                    turn(1_200_000, 101_000, None),
                    Record::Event(AgentEvent::SubagentStarted {
                        id: "outside-1".into(),
                        parent: None,
                        role: None,
                        title: "reviewer".into(),
                        task: None,
                        model: Some("gpt-6-luna".into()),
                    }),
                    Record::Event(AgentEvent::SubagentSession {
                        id: "outside-1".into(),
                        session: helper.into(),
                    }),
                ],
                0,
            )
            .unwrap();
        let spend = read_with(&db, Some(9), &kept).unwrap();
        let lines = &spend[0].lines;
        let line = |agent: Option<&str>, model: &str| {
            let line = lines
                .iter()
                .find(|line| line.agent.as_deref() == agent && line.model.as_deref() == Some(model))
                .unwrap_or_else(|| panic!("{lines:?}"));
            (
                line.name.as_str(),
                line.requests,
                line.input,
                line.cache_read,
                line.output,
                (line.cost_usd.unwrap() * 1e6).round() as u64,
            )
        };
        assert_eq!(lines.len(), 3, "{lines:?}");
        // A long prompt: 1M read at twice $0.10, 100k written out at half again $0.50.
        assert_eq!(
            line(None, "gpt-6-luna"),
            ("Architect", 1, 1_000_000, 0, 100_000, 275_000)
        );
        // 50k fresh at $2, 150k from the cache at $0.20, 1k out at $10.
        assert_eq!(
            line(None, "gpt-6-sol"),
            ("Architect", 1, 50_000, 150_000, 1_000, 140_000)
        );
        // 1M at twice $0.10, and 2M at twice $0.10.
        assert_eq!(
            line(Some("outside-1"), "gpt-6-luna"),
            ("reviewer", 2, 3_000_000, 0, 0, 600_000)
        );
    }

    #[test]
    fn what_was_added_up_another_way_is_added_up_again_where_its_log_is_still_there() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let logs = dir.path().join("projects");
        let mut history = History::open(&db).unwrap();
        history
            .append(
                1,
                &[
                    started("here", "claude-opus-5-5"),
                    started("gone", "claude-opus-5-5"),
                ],
                0,
            )
            .unwrap();
        for session in ["here", "gone"] {
            write(
                &logs.join(format!("p/{session}.jsonl")),
                &[reply(session, "claude-opus-5-5", [1, 0, 0, 1])],
            );
        }
        let spend = read_with(&db, Some(1), &kept(&logs)).unwrap();
        std::fs::remove_file(logs.join("p/gone.jsonl")).unwrap();
        let old = Connection::open(&db).unwrap();
        old.execute_batch("UPDATE spend SET cost = 99.0; UPDATE spend_about SET value = 1;")
            .unwrap();
        drop(old);
        let again = read_with(&db, Some(1), &kept(&logs)).unwrap();
        assert_eq!(again[0].lines[0].requests, 2);
        let fresh = spend[0].lines[0].cost_usd.unwrap() / 2.0;
        assert!((again[0].lines[0].cost_usd.unwrap() - (99.0 + fresh)).abs() < 1e-9);
    }

    #[test]
    fn what_a_local_model_took_is_priced_as_the_architects_model_would_have_been() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("arbor.db");
        let mut history = History::open(&db).unwrap();
        history
            .append(
                3,
                &[
                    started("claude-1", "claude-opus-4-8"),
                    turn(1000, 10, None),
                    Record::Event(AgentEvent::SubagentStarted {
                        id: "w1".into(),
                        parent: None,
                        role: None,
                        title: "chore".into(),
                        task: None,
                        model: Some("qwen3 (local)".into()),
                    }),
                    Record::Event(AgentEvent::SubagentProgress {
                        id: "w1".into(),
                        activity: None,
                        model: None,
                        tokens: Some(2_000_000),
                        tool_uses: None,
                    }),
                ],
                0,
            )
            .unwrap();
        let spend = read_with(&db, Some(3), &kept(&dir.path().join("none"))).unwrap();
        let lines = &spend[0].lines;
        assert_eq!((lines[0].instead_usd, &lines[0].instead_of), (None, &None));
        let (_, price) = PRICES
            .iter()
            .find(|(name, _)| is_of("claude-opus-4-8", name))
            .unwrap();
        assert_eq!(lines[1].instead_of.as_deref(), Some("claude-opus-4-8"));
        assert_eq!(lines[1].instead_usd, Some(2.0 * price.input));
        assert_eq!(lines[1].cost_usd, None);
    }
}
