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
use crate::event::{AgentEvent, NoticeLevel, TextKind};
use crate::images::Image;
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
        /// What the architect was told from its start, on top of its CLI's own system prompt.
        #[serde(default)]
        prompt: Option<String>,
    },
    /// Something an agent reported.
    Event(AgentEvent),
    /// Something said to the architect.
    Said {
        text: String,
        from: Sender,
        /// The images and other files that went along with it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<Image>,
    },
    /// Something the application noted in the architect's terminal.
    Notice { level: NoticeLevel, text: String },
    /// Another session asked this one a question.
    Asked { by: String, question: String },
    /// How the `ask`-th question another session asked this one, counted from 0, turned out.
    Answered { ask: usize, answer: Answer },
    /// The person answered a request for permission.
    Approval { id: String },
    /// The person asked for the agents to be stopped.
    StopAsked,
    /// The architect noted where the work stood: what was done, and what was left. Each note
    /// closes a chapter of the work, and is that chapter's summary.
    Note { done: String, left: String },
    /// Detail from before this point was folded away to keep the history small: `tools` tool
    /// calls with their output, and `texts` passing remarks and stretches of reasoning.
    Folded { tools: u64, texts: u64 },
}

impl Record {
    /// The record to keep for `event`, if it is worth keeping. What only matters while it is
    /// happening is left out: text arriving a few letters at a time (the whole block follows),
    /// what an agent is doing this second, how much of a subscription is used.
    pub fn of(event: &AgentEvent) -> Option<Self> {
        match event {
            AgentEvent::TextDelta { .. }
            | AgentEvent::Activity(_)
            | AgentEvent::Background(_)
            | AgentEvent::Wakeup(_)
            | AgentEvent::RateLimit(_) => None,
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

/// How much may be kept for one feature before its older records are folded whatever notes
/// there are, in bytes.
pub const CEILING: u64 = 1_500_000;
/// How much of the newest of it is then left whole.
pub const KEPT_WHOLE: u64 = 400_000;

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

/// What a session's older records are reduced to, in the order they came.
///
/// A session is a story with a great deal of working shown: every file read, every command
/// and what it printed, every stretch of thinking aloud. That is worth having while the work
/// is fresh and worth little later, when what matters is what was asked, what was said, what
/// each worker reported, which files were changed, and the architect's notes of where things
/// stood. Folding keeps those and lets the rest go:
///
/// - Kept as they are: what was said to the architect and by it, each worker's last word (its
///   report), who was started and how they ended, turns, notes, notices, questions from other
///   sessions.
/// - Kept as one line each: the calls that changed files, without their output.
/// - Let go: every other tool call with its output, requests for permission and their
///   answers, reasoning, and what a worker said along the way before its report.
///
/// A call whose result has not arrived within `records` is left alone, with everything else
/// about it, since the story of it is not over. Where anything was let go, one [`Record::Folded`]
/// stands at the end saying how much. Folding what is already folded changes nothing.
pub fn folded(records: Vec<Record>) -> Vec<Record> {
    use std::collections::{HashMap, HashSet};

    // Calls whose results are here too: only those can go, or be cut down, as a pair.
    let mut finished = HashSet::new();
    // Each worker's last word, and the last count of what it had used.
    let (mut reports, mut counts) = (HashMap::new(), HashMap::new());
    for (at, record) in records.iter().enumerate() {
        match record {
            Record::Event(AgentEvent::ToolResult { id, .. }) => {
                finished.insert(id.clone());
            }
            Record::Event(AgentEvent::Text {
                kind: TextKind::Assistant,
                parent: Some(worker),
                ..
            }) => {
                reports.insert(worker.clone(), at);
            }
            Record::Event(AgentEvent::SubagentProgress { id, .. }) => {
                counts.insert(id.clone(), at);
            }
            _ => {}
        }
    }

    let (mut tools, mut texts) = (0u64, 0u64);
    // The calls that were let go, so that what refers to them goes too.
    let mut gone = HashSet::new();
    let mut kept = Vec::with_capacity(records.len() / 2);
    for (at, record) in records.into_iter().enumerate() {
        match record {
            Record::Folded { tools: t, texts: x } => {
                tools += t;
                texts += x;
            }
            Record::Event(AgentEvent::ToolCall {
                id,
                name,
                summary,
                parent,
                ..
            }) if finished.contains(&id) => {
                if crate::plan::changes_files(&name) {
                    kept.push(Record::Event(AgentEvent::ToolCall {
                        id,
                        name,
                        summary,
                        input: serde_json::Value::Null,
                        parent,
                    }));
                } else {
                    tools += 1;
                    gone.insert(id);
                }
            }
            Record::Event(AgentEvent::ToolResult { id, .. }) if gone.contains(&id) => {}
            Record::Event(AgentEvent::ToolResult {
                id,
                output,
                is_error,
            }) => {
                // A change to a file is kept as its line; what the tool said about it is not.
                let pending = !finished.contains(&id);
                kept.push(Record::Event(AgentEvent::ToolResult {
                    id,
                    output: if pending || is_error {
                        output
                    } else {
                        String::new()
                    },
                    is_error,
                }));
            }
            Record::Event(AgentEvent::PermissionRequest(request))
                if request
                    .tool_call_id
                    .as_ref()
                    .is_some_and(|id| gone.contains(id)) =>
            {
                gone.insert(request.id);
            }
            Record::Event(AgentEvent::PermissionCancelled { id }) | Record::Approval { id }
                if gone.contains(&id) => {}
            Record::Event(AgentEvent::Text {
                kind: TextKind::Reasoning,
                ..
            }) => texts += 1,
            Record::Event(AgentEvent::Text {
                kind: TextKind::Assistant,
                parent: Some(worker),
                ..
            }) if reports.get(&worker) != Some(&at) => texts += 1,
            Record::Event(AgentEvent::SubagentProgress { id, .. })
                if counts.get(&id) != Some(&at) => {}
            other => kept.push(other),
        }
    }
    if tools + texts > 0 {
        kept.push(Record::Folded { tools, texts });
    }
    kept
}

/// How much room must be free inside the file before the file is rewritten without it.
const RECLAIM_FROM: u64 = 2 * 1024 * 1024;

/// Who a line of a feature's story is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Teller {
    /// The person, or something that spoke for them: a schedule, another session.
    Person,
    Architect,
    /// A worker, reporting back.
    Worker,
    /// A note of where the work stood.
    Note,
    /// A change to a file.
    Changed,
    /// Something Arbor itself noted.
    Arbor,
}

/// One line of a feature's story: see [`story`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoryLine {
    pub teller: Teller,
    /// Which worker, for a worker's report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub text: String,
}

/// A feature's records as a story to read through: who said what, each worker's report, the
/// notes, the files that were changed. It is what is left of a conversation once it is folded
/// (see [`folded`]), and reads the same from one that is not.
pub fn story(records: &[Record]) -> Vec<StoryLine> {
    use std::collections::HashMap;

    // What each worker was called when it was started.
    let mut workers: HashMap<&str, &str> = HashMap::new();
    let mut lines: Vec<StoryLine> = Vec::new();
    let mut tell = |teller, name: Option<&str>, text: &str| {
        let text = text.trim();
        if !text.is_empty() {
            lines.push(StoryLine {
                teller,
                name: name.map(str::to_owned),
                text: text.to_owned(),
            });
        }
    };
    for record in records {
        match record {
            Record::Said { text, .. } => tell(Teller::Person, None, text),
            Record::Asked { by, question } => tell(Teller::Person, Some(by), question),
            Record::Note { done, left } => {
                tell(
                    Teller::Note,
                    None,
                    &format!("Done: {}\nLeft: {}", done.trim(), left.trim()),
                );
            }
            Record::Notice { text, .. } => tell(Teller::Arbor, None, text),
            Record::Folded { tools, texts } => tell(
                Teller::Arbor,
                None,
                &format!(
                    "Left out to keep this small: {tools} tool calls with what they printed, and {texts} passing remarks."
                ),
            ),
            Record::Event(AgentEvent::SubagentStarted {
                id, title, role, ..
            }) => {
                workers.insert(id, role.as_deref().unwrap_or(title));
            }
            Record::Event(AgentEvent::Text {
                kind: TextKind::Assistant,
                text,
                parent,
                ..
            }) => match parent {
                None => tell(Teller::Architect, None, text),
                Some(worker) => tell(
                    Teller::Worker,
                    Some(workers.get(worker.as_str()).copied().unwrap_or("worker")),
                    text,
                ),
            },
            Record::Event(AgentEvent::ToolCall { name, summary, .. })
                if crate::plan::changes_files(name) =>
            {
                tell(Teller::Changed, None, summary);
            }
            _ => {}
        }
    }
    lines
}

/// What is noted of a feature as it is put away: the last thing its architect said, and the
/// changes made to files, a line each without repeats.
pub fn summed_up(records: &[Record]) -> (Option<String>, Vec<String>) {
    let lines = story(records);
    let report = lines
        .iter()
        .rev()
        .find(|line| line.teller == Teller::Architect)
        .map(|line| line.text.clone());
    let mut changed: Vec<String> = Vec::new();
    for line in lines.iter().filter(|line| line.teller == Teller::Changed) {
        if !changed.contains(&line.text) {
            changed.push(line.text.clone());
        }
    }
    (report, changed)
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
        // Only this user can read it. It holds everything agents were shown and said, and
        // the files kept beside it for writes under way take their access from it.
        #[cfg(unix)]
        for beside in ["", "-wal", "-shm"] {
            use std::os::unix::fs::PermissionsExt;
            let mut file = path.as_os_str().to_owned();
            file.push(beside);
            let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
        }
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
                     );
                     CREATE TABLE IF NOT EXISTS folds (
                         card INTEGER PRIMARY KEY,
                         upto INTEGER NOT NULL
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
            Ok(rows
                .filter_map(Result::ok)
                .map(|card| card as u64)
                .collect())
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
        let _ = self
            .db
            .execute("DELETE FROM folds WHERE card = ?1", params![card as i64]);
        crate::spend::forget(&self.db, card);
    }

    /// How much is kept for `card`, in bytes.
    pub fn size(&self, card: u64) -> u64 {
        self.db
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(record)), 0) FROM records WHERE card = ?1",
                params![card as i64],
                |row| row.get::<_, i64>(0),
            )
            .map_or(0, |bytes| bytes as u64)
    }

    /// Keep what is kept for `card` from growing without end, by folding its older records
    /// (see [`folded`]). What is left whole is the work in hand and the chapter before it:
    /// everything since the last note but one. And however few notes there are, no more than
    /// [`CEILING`] is kept before all but the newest [`KEPT_WHOLE`] of it is folded.
    ///
    /// Returns how many bytes that saved.
    pub fn compact(&mut self, card: u64) -> u64 {
        let find = || -> rusqlite::Result<i64> {
            // The last note but one, and everything before it.
            let mut notes = self.db.prepare_cached(
                "SELECT seq FROM records WHERE card = ?1 AND record LIKE '{\"note\":%'
                 ORDER BY seq DESC LIMIT 1 OFFSET 1",
            )?;
            let mut before = notes
                .query_row(params![card as i64], |row| row.get::<_, i64>(0))
                .map_or(0, |seq| seq + 1);
            if self.size(card) > CEILING {
                // From the newest back, until what must stay whole is counted off.
                let mut sizes = self.db.prepare_cached(
                    "SELECT seq, LENGTH(record) FROM records WHERE card = ?1 ORDER BY seq DESC",
                )?;
                let mut whole = 0u64;
                let rows = sizes.query_map(params![card as i64], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                })?;
                for (seq, bytes) in rows.filter_map(Result::ok) {
                    whole += bytes as u64;
                    if whole > KEPT_WHOLE {
                        before = before.max(seq + 1);
                        break;
                    }
                }
            }
            Ok(before)
        };
        let Ok(before) = find() else {
            return 0;
        };
        self.fold_before(card, before)
    }

    /// Reduce everything kept for `card` to its story (see [`folded`]), the work in hand
    /// included: for a feature that is done and put away, whose working nobody will look
    /// through again. Returns how many bytes that saved.
    pub fn fold_all(&mut self, card: u64) -> u64 {
        let end = self.db.query_row(
            "SELECT COALESCE(MAX(seq), -1) + 1 FROM records WHERE card = ?1",
            params![card as i64],
            |row| row.get::<_, i64>(0),
        );
        end.map_or(0, |end| self.fold_before(card, end))
    }

    /// Hand back to the disk the room that folding freed inside the file, once there is
    /// enough of it to be worth rewriting the file for. Returns how many bytes that was.
    pub fn reclaim(&mut self) -> u64 {
        let number = |pragma: &str| -> u64 {
            self.db
                .pragma_query_value(None, pragma, |row| row.get::<_, i64>(0))
                .map_or(0, |n| n as u64)
        };
        let free = number("freelist_count") * number("page_size");
        if free < RECLAIM_FROM || self.db.execute_batch("VACUUM").is_err() {
            return 0;
        }
        free
    }

    /// Fold what comes before `before`, unless that much is folded already. Returns how many
    /// bytes that saved.
    fn fold_before(&mut self, card: u64, before: i64) -> u64 {
        let done: i64 = self
            .db
            .query_row(
                "SELECT upto FROM folds WHERE card = ?1",
                params![card as i64],
                |row| row.get(0),
            )
            .unwrap_or(0);
        if before <= done {
            return 0;
        }
        let was = self.size(card);
        if self.fold(card, before).is_err() {
            return 0;
        }
        was.saturating_sub(self.size(card))
    }

    /// Replace the records of `card` that come before `before` with what [`folded`] makes of
    /// them, all at once or not at all.
    fn fold(&mut self, card: u64, before: i64) -> rusqlite::Result<()> {
        let all = self.db.unchecked_transaction()?;
        let (seqs, records) = {
            let mut select = all.prepare_cached(
                "SELECT seq, record FROM records WHERE card = ?1 AND seq < ?2 ORDER BY seq",
            )?;
            let rows = select.query_map(params![card as i64, before], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut seqs = Vec::new();
            let mut records = Vec::new();
            for (seq, text) in rows.filter_map(Result::ok) {
                seqs.push(seq);
                records.extend(serde_json::from_str::<Record>(&text).ok());
            }
            (seqs, records)
        };
        let kept = folded(records);
        all.execute(
            "DELETE FROM records WHERE card = ?1 AND seq < ?2",
            params![card as i64, before],
        )?;
        {
            // Never more than there were, so they go back in the first of the places freed.
            let mut insert = all.prepare_cached(
                "INSERT INTO records (card, seq, at_ms, record) VALUES (?1, ?2, 0, ?3)",
            )?;
            for (seq, record) in seqs.iter().zip(&kept) {
                let text = serde_json::to_string(record).unwrap_or_default();
                insert.execute(params![card as i64, seq, text])?;
            }
        }
        all.execute(
            "INSERT OR REPLACE INTO folds (card, upto) VALUES (?1, ?2)",
            params![card as i64, before],
        )?;
        all.commit()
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
            images: Vec::new(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_history_is_this_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("arbor.db");
        // One made before this was so is closed when it is next opened.
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let _history = History::open(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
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

    fn text(item: &str, kind: TextKind, said: &str, parent: Option<&str>) -> Record {
        Record::Event(AgentEvent::Text {
            item: item.into(),
            kind,
            text: said.into(),
            parent: parent.map(str::to_owned),
        })
    }

    fn call(id: &str, name: &str, summary: &str, parent: Option<&str>) -> Record {
        Record::Event(AgentEvent::ToolCall {
            id: id.into(),
            name: name.into(),
            summary: summary.into(),
            input: serde_json::Value::Null,
            parent: parent.map(str::to_owned),
        })
    }

    fn result(id: &str, output: &str, is_error: bool) -> Record {
        Record::Event(AgentEvent::ToolResult {
            id: id.into(),
            output: output.into(),
            is_error,
        })
    }

    fn progress(id: &str, tokens: u64) -> Record {
        Record::Event(AgentEvent::SubagentProgress {
            id: id.into(),
            activity: None,
            model: None,
            tokens: Some(tokens),
            tool_uses: None,
        })
    }

    fn note(done: &str) -> Record {
        Record::Note {
            done: done.into(),
            left: "The rest.".into(),
        }
    }

    /// A chapter of work with everything in it that folding treats differently.
    fn chapter() -> Vec<Record> {
        use crate::event::{PermissionRequest, SubagentOutcome};
        vec![
            said("Build the parser."),
            Record::Event(AgentEvent::TurnStarted),
            text("r1", TextKind::Reasoning, "Let me think about this.", None),
            text(
                "m1",
                TextKind::Assistant,
                "Handing this to the builder.",
                None,
            ),
            Record::Event(AgentEvent::SubagentStarted {
                id: "a".into(),
                parent: None,
                role: Some("builder".into()),
                title: "Write the parser".into(),
                task: Some("Write src/parser.rs.".into()),
                model: None,
            }),
            call("t1", "Read", "src/lexer.rs", Some("a")),
            result("t1", &"a line of the lexer\n".repeat(400), false),
            text(
                "w1",
                TextKind::Assistant,
                "Reading the lexer first.",
                Some("a"),
            ),
            progress("a", 100),
            call("t2", "Edit", "src/parser.rs", Some("a")),
            result("t2", "The file was edited, here is all of it again…", false),
            // A command that had to be allowed.
            call("t3", "Bash", "cargo test", Some("a")),
            Record::Event(AgentEvent::PermissionRequest(PermissionRequest {
                id: "req1".into(),
                tool: "Bash".into(),
                tool_call_id: Some("t3".into()),
                summary: "cargo test".into(),
                detail: "cargo test".into(),
            })),
            Record::Approval { id: "req1".into() },
            result("t3", "test result: ok", false),
            // A change that failed says why, and goes on saying it.
            call("t4", "Write", "/etc/passwd", Some("a")),
            result("t4", "Permission denied.", true),
            progress("a", 900),
            text(
                "w2",
                TextKind::Assistant,
                "The parser is written and its tests pass.",
                Some("a"),
            ),
            Record::Event(AgentEvent::SubagentFinished {
                id: "a".into(),
                outcome: SubagentOutcome::Completed,
            }),
            // Still running when this chapter is folded: its story is not over.
            call("t5", "Bash", "cargo build --release", None),
            note("The parser."),
        ]
    }

    #[test]
    fn folding_keeps_the_story_and_lets_the_working_go() {
        let whole = chapter();
        let lighter = folded(whole.clone());
        let kept: Vec<&Record> = lighter.iter().collect();
        let all = &whole;
        assert_eq!(
            kept,
            [
                &all[0],                                // what was asked
                &all[1],                                // the turn
                &all[3],                                // what the architect said
                &all[4],                                // who was started, and on what
                &all[9],                                // the file it changed, as a line
                &result("t2", "", false),               // without what the tool said of it
                &all[15],                               // the change that failed,
                &all[16],                               // and why
                &all[17],                               // the last count of what it used
                &all[18],                               // the worker's report
                &all[19],                               // how it ended
                &all[20],                               // the command still running
                &all[21],                               // the note
                &Record::Folded { tools: 2, texts: 2 }, // and how much went
            ]
        );
        let bytes = |records: &[Record]| serde_json::to_string(records).unwrap().len();
        assert!(
            bytes(&lighter) * 4 < bytes(&whole),
            "a quarter the size at most"
        );

        // Folding it again changes nothing, and what was folded before is counted with what
        // is folded now.
        assert_eq!(folded(lighter.clone()), lighter);
        let mut more = lighter.clone();
        more.extend([
            result("t5", "Finished release build.", false),
            text("r2", TextKind::Reasoning, "Now the next thing.", None),
        ]);
        let again = folded(more);
        assert_eq!(again.last(), Some(&Record::Folded { tools: 3, texts: 3 }));
        assert!(
            !again.contains(&all[20]),
            "the command has ended, so it goes like the rest"
        );

        // Nothing to let go: nothing is said about folding.
        let plain = vec![said("Hello."), note("Nothing yet.")];
        assert_eq!(folded(plain.clone()), plain);
    }

    /// [`chapter`] as the `n`-th of several: the same work, by agents and calls of its own.
    fn chapter_no(n: usize) -> Vec<Record> {
        let own = serde_json::to_string(&chapter()).unwrap();
        let own = [
            "\"a\"", "\"t1\"", "\"t2\"", "\"t3\"", "\"t4\"", "\"t5\"", "\"req1\"",
        ]
        .iter()
        .fold(own, |text, id| {
            text.replace(id, &format!("{}-{n}\"", &id[..id.len() - 1]))
        });
        serde_json::from_str(&own).unwrap()
    }

    #[test]
    fn older_chapters_are_folded_and_the_newest_are_left_whole() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(&dir.path().join("arbor.db")).unwrap();
        // Three chapters, each closed by a note, and work in hand after the last.
        for n in 0..3 {
            history.append(1, &chapter_no(n), n as u64).unwrap();
        }
        history.append(1, &chapter_no(3)[..8], 3).unwrap();
        history.append(2, &chapter(), 0).unwrap();
        let (before, other) = (history.size(1), history.size(2));

        let saved = history.compact(1);
        assert!(saved > 0);
        assert_eq!(history.size(1), before - saved);
        assert_eq!(history.size(2), other, "another feature's is not touched");
        // Everything up to the last note but one went to its fold: the first two chapters.
        // The chapter just closed and the work in hand are whole, in their order, after it.
        let kept = history.of(1);
        let fold = kept
            .iter()
            .position(|r| matches!(r, Record::Folded { .. }))
            .unwrap();
        let mut old = chapter_no(0);
        old.extend(chapter_no(1));
        assert_eq!(kept[..=fold], folded(old)[..]);
        assert_eq!(kept[fold], Record::Folded { tools: 4, texts: 4 });
        let mut recent = chapter_no(2);
        recent.extend_from_slice(&chapter_no(3)[..8]);
        assert_eq!(kept[fold + 1..], recent[..]);
        // Each worker's report is still there, the older ones too.
        let reports = kept
            .iter()
            .filter(|r| matches!(r, Record::Event(AgentEvent::Text { text, .. }) if text.starts_with("The parser is written")))
            .count();
        assert_eq!(reports, 3);

        // Nothing new to fold: nothing is done. A fourth note, and the third chapter goes too.
        assert_eq!(history.compact(1), 0);
        history.append(1, &chapter_no(3)[8..], 4).unwrap();
        assert!(history.compact(1) > 0);
        let kept = history.of(1);
        let folds: Vec<&Record> = kept
            .iter()
            .filter(|r| matches!(r, Record::Folded { .. }))
            .collect();
        assert_eq!(
            folds,
            [&Record::Folded { tools: 6, texts: 6 }],
            "one account of all that was folded"
        );
        assert_eq!(kept[kept.len() - chapter().len()..], chapter_no(3)[..]);
        // What is added afterwards still goes on the end.
        history.append(1, &[said("And then?")], 5).unwrap();
        assert_eq!(history.of(1).last(), Some(&said("And then?")));

        // A feature begun again has nothing folded and nothing to remember of folding.
        history.forget(1);
        history.append(1, &chapter(), 6).unwrap();
        assert_eq!(history.compact(1), 0, "one chapter: nothing is old yet");
        assert_eq!(history.of(1), chapter());
    }

    #[test]
    fn a_history_with_no_notes_is_still_kept_from_growing_without_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(&dir.path().join("arbor.db")).unwrap();
        // An architect that never notes anything, and a great deal of tool output.
        let noisy: Vec<Record> = (0..300)
            .flat_map(|n| {
                let id = format!("t{n}");
                [
                    call(&id, "Read", "src/big.rs", None),
                    result(&id, &"x".repeat(8_000), false),
                ]
            })
            .collect();
        history.append(1, &noisy, 0).unwrap();
        assert!(history.size(1) > CEILING);
        assert!(history.compact(1) > 0);
        let size = history.size(1);
        assert!(size <= KEPT_WHOLE + 20_000, "{size}");
        // The newest of it is whole.
        assert_eq!(history.of(1).last(), noisy.last());

        // Under the ceiling, and with no notes, it is left alone.
        history.append(2, &noisy[..20], 0).unwrap();
        assert_eq!(history.compact(2), 0);
        assert_eq!(history.of(2), noisy[..20]);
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
        assert_eq!(
            Record::of(&AgentEvent::Activity(Some("Reading".into()))),
            None
        );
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
        let Some(Record::Event(AgentEvent::ToolResult { output, .. })) = Record::of(&result) else {
            panic!("a tool's result is kept");
        };
        assert!(output.len() < long.len() / 2, "{}", output.len());
        assert!(output.starts_with("start") && output.ends_with("end"));
        assert!(output.contains("characters left out"));
        assert_eq!(shortened("short"), "short");
    }

    #[test]
    fn a_feature_put_away_keeps_its_story_and_lets_its_working_go() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::open(&dir.path().join("arbor.db")).unwrap();
        let call = |id: &str, name: &str, summary: &str| {
            Record::Event(AgentEvent::ToolCall {
                id: id.into(),
                name: name.into(),
                summary: summary.into(),
                input: serde_json::json!({ "much": "x".repeat(4000) }),
                parent: None,
            })
        };
        let result = |id: &str| {
            Record::Event(AgentEvent::ToolResult {
                id: id.into(),
                output: "y".repeat(8000),
                is_error: false,
            })
        };
        let text = |text: &str| {
            Record::Event(AgentEvent::Text {
                item: "i".into(),
                kind: TextKind::Assistant,
                text: text.into(),
                parent: None,
            })
        };
        let records = vec![
            said("Fix the total"),
            call("1", "Read", "cart.py"),
            result("1"),
            call("2", "Edit", "cart.py: add tax"),
            result("2"),
            call("3", "Edit", "cart.py: add tax"),
            result("3"),
            text("The total now includes tax."),
        ];
        history.append(1, &records, 0).unwrap();
        let (report, changed) = summed_up(&history.of(1));
        assert_eq!(report.as_deref(), Some("The total now includes tax."));
        assert_eq!(changed, vec!["cart.py: add tax".to_owned()]);

        // Not a chapter of it was closed by a note, and all of it is folded all the same.
        let was = history.size(1);
        let saved = history.fold_all(1);
        assert!(saved > was / 2, "{saved} of {was}");
        assert_eq!(history.fold_all(1), 0, "there is nothing left to fold");

        let told: Vec<(Teller, String)> = story(&history.of(1))
            .into_iter()
            .map(|line| (line.teller, line.text))
            .collect();
        assert_eq!(told[0], (Teller::Person, "Fix the total".to_owned()));
        assert_eq!(told[1], (Teller::Changed, "cart.py: add tax".to_owned()));
        assert_eq!(
            told[3],
            (Teller::Architect, "The total now includes tax.".to_owned())
        );
        assert_eq!(told[4].0, Teller::Arbor);
        assert!(told[4].1.contains("1 tool calls"), "{}", told[4].1);
    }
}
