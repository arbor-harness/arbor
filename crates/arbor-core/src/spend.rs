//! What a feature's agents used, split by who used it and on which model.
//!
//! A turn's own summary gives one number for everything read, with what was read back from
//! the cache folded into it, and says nothing of the workers. Claude Code keeps more: a log
//! of every request a session made, the architect's in one file and each sub-agent's in its
//! own, each request with its model and its tokens apart: read fresh, written to the cache,
//! read back from it, and written out. [`read`] adds those up for a feature's sessions.
//!
//! Claude Code clears its logs away after a while, so what was added up is kept in Arbor's own
//! database, beside the records, and read from there once a log is gone. A log is read again
//! only when it has grown.
//!
//! Where there is no log (another provider's session, or one whose log went before it was
//! ever read) all that is known is what the records say: a total per turn, and a total per
//! worker. Those are given as they are, marked as not split.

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
    read_with(db, card, &claude_logs())
}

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

fn read_with(db: &Path, card: Option<u64>, logs: &Path) -> Result<Vec<FeatureSpend>, String> {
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
             PRIMARY KEY (card, session, agent, model)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS spend_logs (
             card    INTEGER NOT NULL,
             session TEXT    NOT NULL,
             bytes   INTEGER NOT NULL,
             PRIMARY KEY (card, session)
         ) WITHOUT ROWID;",
    )
    .map_err(text)?;
    let cards = match card {
        Some(card) => vec![card],
        None => {
            let mut select = db
                .prepare("SELECT DISTINCT card FROM records ORDER BY card")
                .map_err(text)?;
            let cards = select
                .query_map([], |row| row.get::<_, i64>(0))
                .map_err(text)?
                .filter_map(Result::ok)
                .map(|card| card as u64)
                .collect();
            cards
        }
    };
    let index = sessions_logged(logs);
    cards
        .into_iter()
        .map(|card| of_card(&db, card, &index).map_err(text))
        .collect()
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
    model: Option<String>,
    tokens: u64,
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
                id, title, model, ..
            } => {
                if !workers.iter().any(|(known, _)| *known == id) {
                    workers.push((
                        id,
                        Worker {
                            name: title,
                            model,
                            tokens: 0,
                        },
                    ));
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

/// A session's log: the architect's file, and each sub-agent's with what is said of it.
struct Log {
    main: PathBuf,
    /// The file, the id the sub-agent was announced with, and what to call it.
    agents: Vec<(PathBuf, String, String)>,
    bytes: u64,
}

fn log_of(main: &Path) -> Log {
    let size = |path: &Path| std::fs::metadata(path).map(|file| file.len()).unwrap_or(0);
    let mut log = Log {
        main: main.to_owned(),
        agents: Vec::new(),
        bytes: size(main),
    };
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
            log.bytes += size(&path);
            log.agents.push((path, id, name));
        }
    }
    log.agents.sort();
    log
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Used {
    requests: u64,
    input: u64,
    cache_write: u64,
    cache_read: u64,
    output: u64,
    cost: Option<f64>,
}

/// Dollars for a million tokens: read fresh, read back from the cache, and written.
struct Price {
    input: f64,
    cache_read: f64,
    output: f64,
}

/// Anthropic's list prices, as of November 2026. The first name a model's id starts with is
/// its family; the more exact names come first.
const PRICES: &[(&str, Price)] = &[
    ("claude-fable-5-2", price(8.0, 0.20, 40.0)),
    ("claude-mythos-5-2", price(8.0, 0.20, 40.0)),
    ("claude-fable-5", price(10.0, 1.0, 50.0)),
    ("claude-mythos-5", price(10.0, 1.0, 50.0)),
    ("claude-opus-5-5", price(4.0, 0.20, 20.0)),
    ("claude-opus-5", price(5.0, 0.50, 25.0)),
    ("claude-opus-4", price(5.0, 0.50, 25.0)),
    ("claude-sonnet-5-5", price(2.0, 0.10, 10.0)),
    ("claude-sonnet-5", price(2.0, 0.20, 10.0)),
    ("claude-sonnet-4", price(3.0, 0.30, 15.0)),
    ("claude-haiku-5-5", price(0.10, 0.01, 0.50)),
    ("claude-haiku-4-5", price(1.0, 0.10, 5.0)),
];

const fn price(input: f64, cache_read: f64, output: f64) -> Price {
    Price {
        input,
        cache_read,
        output,
    }
}

/// What one request cost. Writing to the cache costs more than reading fresh: a quarter more
/// to keep it five minutes, twice as much to keep it an hour.
fn cost(model: &str, usage: &Value) -> Option<f64> {
    let (_, price) = PRICES.iter().find(|(name, _)| model.starts_with(name))?;
    let count = |value: &Value| value.as_u64().unwrap_or(0) as f64;
    let written = count(&usage["cache_creation_input_tokens"]);
    let hour = count(&usage["cache_creation"]["ephemeral_1h_input_tokens"]).min(written);
    let dollars = count(&usage["input_tokens"]) * price.input
        + (written - hour) * price.input * 1.25
        + hour * price.input * 2.0
        + count(&usage["cache_read_input_tokens"]) * price.cache_read
        + count(&usage["output_tokens"]) * price.output;
    Some(dollars / 1_000_000.0)
}

/// Add what the requests logged in `file` used to `used`, by model. A request is logged once
/// for each block of its reply, and again in a session that carried on from this one, so one
/// already in `seen` is not counted twice.
fn add_up(file: &Path, seen: &mut HashSet<String>, used: &mut HashMap<String, Used>) {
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
            *sum.cost.get_or_insert(0.0) += dollars;
        }
    }
}

fn of_card(
    db: &Connection,
    card: u64,
    index: &HashMap<String, PathBuf>,
) -> rusqlite::Result<FeatureSpend> {
    // Only the few kinds of record that say what was used, of the many there are.
    let records: Vec<Record> = {
        let mut select = db.prepare_cached(
            "SELECT record FROM records WHERE card = ?1 AND (
                 record LIKE '{\"event\":{\"SessionStarted\"%'
                 OR record LIKE '{\"event\":{\"TurnFinished\"%'
                 OR record LIKE '{\"event\":{\"SubagentStarted\"%'
                 OR record LIKE '{\"event\":{\"SubagentProgress\"%')
             ORDER BY seq",
        )?;
        let rows = select.query_map(params![card as i64], |row| row.get::<_, String>(0))?;
        rows.filter_map(Result::ok)
            .filter_map(|text| serde_json::from_str(&text).ok())
            .collect()
    };
    let (sessions, workers) = told(records.into_iter());

    let logs: Vec<(&str, Log)> = sessions
        .iter()
        .filter_map(|told| Some((told.session.as_str(), log_of(index.get(&told.session)?))))
        .collect();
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
            let mut files = vec![(&log.main, "", "")];
            for (file, id, name) in &log.agents {
                files.push((file, id.as_str(), name.as_str()));
            }
            // Two files can be of one sub-agent, when it was sent back to carry on.
            let mut by_agent: Vec<(&str, &str, HashMap<String, Used>)> = Vec::new();
            for (file, id, name) in files {
                let at = by_agent
                    .iter()
                    .position(|(known, ..)| *known == id)
                    .unwrap_or_else(|| {
                        by_agent.push((id, name, HashMap::new()));
                        by_agent.len() - 1
                    });
                add_up(file, &mut seen, &mut by_agent[at].2);
            }
            for (id, name, used) in by_agent {
                for (model, used) in used {
                    all.execute(
                        "INSERT INTO spend (card, session, agent, model, name, requests, input,
                                            cache_write, cache_read, output, cost)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
                            used.cost,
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
            "SELECT agent, model, name, requests, input, cache_write, cache_read, output, cost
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
        if worker.tokens > 0 {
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
            });
        }
    }
    Ok(FeatureSpend { card, lines })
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

        let spend = read_with(&db, Some(7), &logs).unwrap();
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
        let worker = &lines[1];
        assert_eq!(worker.agent.as_deref(), Some("toolu_1"));
        assert_eq!(worker.name, "Find the decoder");
        assert_eq!(worker.model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!((worker.requests, worker.input, worker.output), (1, 10, 20));

        // Claude Code clears the log away; what was read of it is still known.
        std::fs::remove_dir_all(&logs).unwrap();
        assert_eq!(read_with(&db, None, &logs).unwrap(), spend);

        history.forget(7);
        assert!(read_with(&db, Some(7), &logs).unwrap()[0].lines.is_empty());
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
        let spend = read_with(&db, Some(3), &dir.path().join("none")).unwrap();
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
        let spend = read_with(&db, Some(1), &logs).unwrap();
        assert_eq!(spend[0].lines.len(), 1);
        assert_eq!(spend[0].lines[0].requests, 2);
        // Reading again changes nothing.
        assert_eq!(read_with(&db, Some(1), &logs).unwrap(), spend);
    }
}
