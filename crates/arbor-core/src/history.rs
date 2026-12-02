//! What every feature's agents did, kept on disk as it happens.
//!
//! A session lives in memory: the tree of agents, each one's terminal, how far the team is
//! through its plan. All of that is built from a stream of small things that happened, so
//! keeping the stream is keeping the session. [`Record`] is one such thing, [`History`] is
//! where they are kept, and [`crate::run::Run::restored`] turns a feature's records back into
//! the session it had, which is how a session outlives the application being closed, or
//! killed, in the middle of work.
//!
//! The records are rows in an SQLite database, one file beside the board. A row is written
//! the moment its thing happens and is whole or absent, never half there, so nothing already
//! written is lost however the application ends.

use std::path::Path;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::agent::{Role, Stage};
use crate::event::{AgentEvent, NoticeLevel};
use crate::transcript::{Answer, Sender};

/// One thing that happened in a feature's session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Record {
    /// Agents were started for the feature, with this team and plan: a new conversation, or
    /// the earlier one `resumed`.
    Launched {
        team: Vec<Role>,
        stages: Vec<Stage>,
        resumed: bool,
    },
    /// Something an agent reported.
    Event(AgentEvent),
    /// Something said to the architect.
    Said { text: String, from: Sender },
    /// Something the application noted in the architect's terminal.
    Notice { level: NoticeLevel, text: String },
    /// Another session asked this one a question.
    Asked { by: String, question: String },
    /// How the question recorded as the architect's `at`-th entry turned out.
    Answered { at: usize, answer: Answer },
    /// The person answered a request for permission.
    Approval { id: String },
    /// The person asked for the agents to be stopped.
    StopAsked,
}

impl Record {
    /// The record to keep for `event`, if it is worth keeping. What only matters while it is
    /// happening is left out: text arriving a few letters at a time (the whole block follows),
    /// what an agent is doing this second, how much of a subscription is used.
    pub fn of(event: &AgentEvent) -> Option<Self> {
        match event {
            AgentEvent::TextDelta { .. } | AgentEvent::Activity(_) | AgentEvent::RateLimit(_) => {
                None
            }
            // A sub-agent's passing activity is of the moment; what it has used so far is not.
            AgentEvent::SubagentProgress {
                tokens: None,
                tool_uses: None,
                model: None,
                ..
            } => None,
            // What a tool was given can be as large as the file it wrote. A terminal shows
            // the one-line summary, so that is what is kept.
            AgentEvent::ToolCall {
                id,
                name,
                summary,
                parent,
                ..
            } => Some(Self::Event(AgentEvent::ToolCall {
                id: id.clone(),
                name: name.clone(),
                summary: summary.clone(),
                input: serde_json::Value::Null,
                parent: parent.clone(),
            })),
            AgentEvent::ToolResult {
                id,
                output,
                is_error,
            } => Some(Self::Event(AgentEvent::ToolResult {
                id: id.clone(),
                output: shortened(output),
                is_error: *is_error,
            })),
            other => Some(Self::Event(other.clone())),
        }
    }
}

/// The most of a tool's output that is kept. Enough to read what happened; a whole file that
/// was printed is on disk anyway.
const OUTPUT_KEPT: usize = 16_000;

/// `output`, or its beginning and end if it is very long.
fn shortened(output: &str) -> String {
    if output.len() <= OUTPUT_KEPT {
        return output.to_owned();
    }
    let boundary = |mut at: usize| {
        while !output.is_char_boundary(at) {
            at += 1;
        }
        at
    };
    let (head, tail) = (
        boundary(OUTPUT_KEPT * 3 / 4),
        boundary(output.len() - OUTPUT_KEPT / 4),
    );
    format!(
        "{}\n… {} characters left out of what Arbor keeps …\n{}",
        &output[..head],
        tail - head,
        &output[tail..]
    )
}

/// Where the records are kept.
#[derive(Debug)]
pub struct History {
    db: Connection,
}

impl History {
    /// Open the history kept in the file at `path`, making it if it is not there.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        let db = Connection::open(path).map_err(|error| error.to_string())?;
        // Written to a log first and folded in later: quick, and safe against the
        // application being killed mid-write.
        db.pragma_update(None, "journal_mode", "WAL")
            .and_then(|()| db.pragma_update(None, "synchronous", "NORMAL"))
            .and_then(|()| {
                db.execute_batch(
                    "CREATE TABLE IF NOT EXISTS records (
                         card   INTEGER NOT NULL,
                         seq    INTEGER NOT NULL,
                         at_ms  INTEGER NOT NULL,
                         record TEXT    NOT NULL,
                         PRIMARY KEY (card, seq)
                     ) WITHOUT ROWID;
                     CREATE TABLE IF NOT EXISTS agents (
                         card   INTEGER PRIMARY KEY,
                         pid    INTEGER NOT NULL,
                         binary TEXT    NOT NULL
                     );",
                )
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { db })
    }

    /// Add to the end of what is kept for `card`.
    pub fn append(&mut self, card: u64, records: &[Record], at_ms: u64) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        let write = || -> rusqlite::Result<()> {
            let all = self.db.unchecked_transaction()?;
            let mut seq: i64 = all.query_row(
                "SELECT COALESCE(MAX(seq), 0) FROM records WHERE card = ?1",
                params![card as i64],
                |row| row.get(0),
            )?;
            {
                let mut insert = all.prepare_cached(
                    "INSERT INTO records (card, seq, at_ms, record) VALUES (?1, ?2, ?3, ?4)",
                )?;
                for record in records {
                    seq += 1;
                    let text = serde_json::to_string(record).unwrap_or_default();
                    insert.execute(params![card as i64, seq, at_ms as i64, text])?;
                }
            }
            all.commit()
        };
        write().map_err(|error| error.to_string())
    }

    /// Everything kept for `card`, oldest first. A record this version cannot read, such as
    /// one written by a later version, is skipped rather than costing the rest.
    pub fn of(&self, card: u64) -> Vec<Record> {
        let read = || -> rusqlite::Result<Vec<Record>> {
            let mut select = self
                .db
                .prepare_cached("SELECT record FROM records WHERE card = ?1 ORDER BY seq")?;
            let rows = select.query_map(params![card as i64], |row| row.get::<_, String>(0))?;
            Ok(rows
                .filter_map(Result::ok)
                .filter_map(|text| serde_json::from_str(&text).ok())
                .collect())
        };
        read().unwrap_or_default()
    }

    /// The cards anything is kept for.
    pub fn cards(&self) -> Vec<u64> {
        let read = || -> rusqlite::Result<Vec<u64>> {
            let mut select = self
                .db
                .prepare_cached("SELECT DISTINCT card FROM records ORDER BY card")?;
            let rows = select.query_map([], |row| row.get::<_, i64>(0))?;
            Ok(rows.filter_map(Result::ok).map(|card| card as u64).collect())
        };
        read().unwrap_or_default()
    }

    /// An agent process was started for `card`: `pid`, running the executable called
    /// `binary`. Noted so that, should the application die before the agent does, the next
    /// run of it can find the agent and stop it rather than leave it working unseen.
    pub fn agent_started(&mut self, card: u64, pid: u32, binary: &str) {
        let _ = self.db.execute(
            "INSERT OR REPLACE INTO agents (card, pid, binary) VALUES (?1, ?2, ?3)",
            params![card as i64, i64::from(pid), binary],
        );
    }

    /// The agent process of `card` is gone.
    pub fn agent_gone(&mut self, card: u64) {
        let _ = self
            .db
            .execute("DELETE FROM agents WHERE card = ?1", params![card as i64]);
    }

    /// The agent processes that were started and never seen to go, as (pid, executable), and
    /// with that forgotten: they are for whoever asks to deal with.
    pub fn take_agents(&mut self) -> Vec<(u32, String)> {
        let read = || -> rusqlite::Result<Vec<(u32, String)>> {
            let mut select = self.db.prepare("SELECT pid, binary FROM agents")?;
            let rows = select.query_map([], |row| {
                Ok((row.get::<_, i64>(0)? as u32, row.get::<_, String>(1)?))
            })?;
            Ok(rows.filter_map(Result::ok).collect())
        };
        let agents = read().unwrap_or_default();
        let _ = self.db.execute("DELETE FROM agents", []);
        agents
    }

    /// Forget everything kept for `card`: it is gone, or begins again from nothing.
    pub fn forget(&mut self, card: u64) {
        let _ = self
            .db
            .execute("DELETE FROM records WHERE card = ?1", params![card as i64]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::TextKind;

    fn said(text: &str) -> Record {
        Record::Said {
            text: text.into(),
            from: Sender::Person,
        }
    }

    #[test]
    fn what_is_written_is_there_when_the_file_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/arbor.db");
        let mut history = History::open(&path).unwrap();
        history.append(7, &[said("one"), said("two")], 10).unwrap();
        history.append(9, &[said("other")], 11).unwrap();
        history.append(7, &[said("three")], 12).unwrap();
        history.append(7, &[], 13).unwrap();
        drop(history);

        let mut history = History::open(&path).unwrap();
        assert_eq!(history.cards(), [7, 9]);
        assert_eq!(history.of(7), [said("one"), said("two"), said("three")]);
        assert_eq!(history.of(8), []);

        // A card that starts again, or is deleted, leaves nothing behind; others are untouched.
        history.forget(7);
        assert_eq!(history.of(7), []);
        assert_eq!(history.of(9), [said("other")]);
        history.append(7, &[said("afresh")], 14).unwrap();
        assert_eq!(history.of(7), [said("afresh")]);

        // Agents that were started and not seen to go are there for the next run to find,
        // once.
        history.agent_started(7, 4242, "claude");
        history.agent_started(9, 4343, "codex");
        history.agent_started(7, 4444, "claude");
        history.agent_gone(9);
        drop(history);
        let mut history = History::open(&path).unwrap();
        assert_eq!(history.take_agents(), [(4444, "claude".to_owned())]);
        assert_eq!(history.take_agents(), []);
    }

    #[test]
    fn a_record_that_cannot_be_read_does_not_cost_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("arbor.db");
        let mut history = History::open(&path).unwrap();
        history.append(1, &[said("before")], 1).unwrap();
        history
            .db
            .execute(
                "INSERT INTO records (card, seq, at_ms, record) VALUES (1, 2, 2, ?1)",
                params![r#"{"something_from_the_future":{}}"#],
            )
            .unwrap();
        history.append(1, &[said("after")], 3).unwrap();
        assert_eq!(history.of(1), [said("before"), said("after")]);
    }

    #[test]
    fn only_what_is_worth_having_later_is_kept() {
        let delta = AgentEvent::TextDelta {
            item: "m1".into(),
            kind: TextKind::Assistant,
            text: "Hel".into(),
            parent: None,
        };
        assert_eq!(Record::of(&delta), None);
        assert_eq!(Record::of(&AgentEvent::Activity(Some("Reading".into()))), None);
        let passing = AgentEvent::SubagentProgress {
            id: "a".into(),
            activity: Some("Reading".into()),
            model: None,
            tokens: None,
            tool_uses: None,
        };
        assert_eq!(Record::of(&passing), None);
        let counted = AgentEvent::SubagentProgress {
            id: "a".into(),
            activity: None,
            model: None,
            tokens: Some(1200),
            tool_uses: Some(3),
        };
        assert_eq!(Record::of(&counted), Some(Record::Event(counted.clone())));

        // A whole block of text is kept as it is.
        let text = AgentEvent::Text {
            item: "m1".into(),
            kind: TextKind::Assistant,
            text: "Hello.".into(),
            parent: None,
        };
        assert_eq!(Record::of(&text), Some(Record::Event(text.clone())));

        // A tool call keeps its line of summary, not the file it wrote.
        let call = AgentEvent::ToolCall {
            id: "t1".into(),
            name: "Write".into(),
            summary: "src/big.rs".into(),
            input: serde_json::json!({ "content": "x".repeat(50_000) }),
            parent: Some("a".into()),
        };
        let Some(Record::Event(AgentEvent::ToolCall { input, summary, .. })) = Record::of(&call)
        else {
            panic!("a tool call is kept");
        };
        assert!(input.is_null());
        assert_eq!(summary, "src/big.rs");

        // And very long output keeps its beginning and its end.
        let long = format!("start{}é{}end", "a".repeat(20_000), "b".repeat(20_000));
        let result = AgentEvent::ToolResult {
            id: "t1".into(),
            output: long.clone(),
            is_error: false,
        };
        let Some(Record::Event(AgentEvent::ToolResult { output, .. })) = Record::of(&result)
        else {
            panic!("a tool's result is kept");
        };
        assert!(output.len() < long.len() / 2, "{}", output.len());
        assert!(output.starts_with("start") && output.ends_with("end"));
        assert!(output.contains("characters left out"));
        assert_eq!(shortened("short"), "short");
    }
}
