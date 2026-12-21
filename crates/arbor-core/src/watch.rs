//! Watches: work started when something appears or changes, wherever Arbor can read it.
//!
//! A schedule that checks for news wakes a model every time it comes due, finds nothing most
//! of the time, and still reacts late. A watch has Arbor do the checking with no model at
//! all, and wakes one only when there is something to judge.
//!
//! A watch reads a [`Source`] every so often: a read-only tool of a tool server, a web address
//! read with GET, or a command that prints what it finds. Its [`Reading`] says how items are
//! picked out of what comes back, and its [`Memory`] says which of them are news: see
//! [`reading`] and [`memory`]. No part of this knows any service by name.
//!
//! What one check found is put to the watch's triage model in a single turn with no tools
//! ([`triage`]), which says of each item whether to ignore it, note it, join it to a run
//! already known, or start work. Work is a run: a session of its own that belongs to the
//! watch, kept off the board as a schedule's run is, started as the agent, the workflow or
//! the lone architect the watch names, with nobody there to ask and so with what it may do
//! fixed by the watch. One item has one run, which is told what happens to the item later.

pub mod memory;
pub mod read;
pub mod reading;
pub mod sentence;
pub mod setup;
pub mod triage;

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent::PermissionMode;
use crate::board::Maker;
use crate::servers::{Secret, Values, write_private};

pub use memory::{Event, Happened, Memory};
pub use reading::Reading;

/// How often a watch checks unless told otherwise, in seconds.
pub const USUAL_EVERY_SECS: u64 = 60;
/// The least time between two checks, in seconds, and the most: a day.
pub const LEAST_EVERY_SECS: u64 = 30;
pub const MOST_EVERY_SECS: u64 = 24 * 60 * 60;
/// How many runs one watch has at work at once. The rest wait.
pub const RUNS_AT_ONCE: usize = 3;
/// How old news may be and still start anything, and how long after a run ended a change to
/// its item is taken up in that same run: a day, in milliseconds.
pub const A_DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// How many lines of its log a watch keeps.
const LOG_KEPT: usize = 300;
/// How many runs a watch remembers, and how many of those keep their sessions.
const RUNS_KEPT: usize = 40;
pub const SESSIONS_KEPT: usize = 12;
/// How many items a watch holds for a triage model that cannot be asked. Beyond that the
/// oldest are let go, and listed as missed.
const HELD_KEPT: usize = 500;
/// How many verdicts marked wrong are kept as examples.
const EXAMPLES_KEPT: usize = 20;
/// The most of an item that a line of the log or an example keeps, in characters.
const MOST_LOGGED: usize = 600;
/// The most of a run's report that is kept, in characters.
const MOST_OF_A_REPORT: usize = 12_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    /// Its id, which is never a tool server's or a local model's: what its source is sent
    /// along is kept with theirs.
    pub id: u64,
    pub name: String,
    pub source: Source,
    /// What to watch for, as the person said it when the reading was worked out.
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub reading: Reading,
    #[serde(default)]
    pub counts: Counts,
    /// How often it checks, in seconds.
    #[serde(default = "usual_every")]
    pub every_secs: u64,
    /// What matters here and what does not, in the person's words, for triage to go by.
    #[serde(default)]
    pub brief: String,
    /// The model that sorts what a check found.
    pub triage: Model,
    pub start: Start,
    pub enabled: bool,
    /// Who set it up, when that was not the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<String>,
    /// Whose agent set it up with the application's tools. Only that one's agents may change or
    /// delete it, besides the person. `None` for what the person set up, and for anything set
    /// up before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<Maker>,
    /// Why it is switched off until the person switches it on, when Arbor switched it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
    /// Verdicts the person marked wrong, which triage is shown.
    #[serde(default)]
    pub examples: Vec<Example>,
}

fn usual_every() -> u64 {
    USUAL_EVERY_SECS
}

/// Where a watch reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// A tool of one of the person's tool servers, which the server marks as only reading.
    Tool {
        server: u64,
        tool: String,
        #[serde(default)]
        arguments: Value,
    },
    /// A web address, read with GET and nothing else.
    Address {
        url: String,
        /// The headers sent with it, by name. Their values are kept as a tool server's are.
        #[serde(default)]
        headers: Vec<String>,
    },
    /// A command on this computer that prints what it finds, run with no shell.
    Command {
        command: String,
        /// The environment variables it is given, by name. Their values are kept likewise.
        #[serde(default)]
        env: Vec<String>,
    },
}

impl Source {
    /// Whether Arbor cannot tell that reading it only reads: a command does what it does, and
    /// an address is whatever answers there. Only the person switches such a watch on.
    pub fn unchecked(&self) -> bool {
        !matches!(self, Self::Tool { .. })
    }
}

/// [`Source`] as an interface sends it: with the values of what is sent along, for those the
/// person entered.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceDraft {
    Tool {
        server: u64,
        tool: String,
        #[serde(default)]
        arguments: Value,
    },
    Address {
        url: String,
        #[serde(default)]
        headers: Vec<Secret>,
    },
    Command {
        command: String,
        #[serde(default)]
        env: Vec<Secret>,
    },
}

impl SourceDraft {
    /// The source this makes and the values to keep for it. One given no value keeps the one
    /// in `kept`.
    pub fn settle(self, kept: Option<&Values>) -> (Source, Values) {
        let mut values = Values::new();
        let mut names = |secrets: Vec<Secret>| -> Vec<String> {
            let mut names = Vec::new();
            for secret in secrets {
                let name = secret.name.trim().to_owned();
                if name.is_empty() {
                    continue;
                }
                let value = secret
                    .value
                    .map(|value| value.trim().to_owned())
                    .or_else(|| kept.and_then(|kept| kept.get(&name).cloned()));
                if let Some(value) = value {
                    values.insert(name.clone(), value);
                }
                names.push(name);
            }
            names
        };
        let source = match self {
            Self::Tool {
                server,
                tool,
                arguments,
            } => Source::Tool {
                server,
                tool: tool.trim().to_owned(),
                arguments: match arguments {
                    Value::Null => Value::Object(serde_json::Map::new()),
                    arguments => arguments,
                },
            },
            Self::Address { url, headers } => Source::Address {
                url: url.trim().to_owned(),
                headers: names(headers),
            },
            Self::Command { command, env } => Source::Command {
                command: command.trim().to_owned(),
                env: names(env),
            },
        };
        (source, values)
    }

    /// Why it cannot be used, if it cannot, as far as that shows without trying it.
    pub fn problem(&self) -> Option<String> {
        match self {
            Self::Tool {
                tool, arguments, ..
            } => {
                if tool.trim().is_empty() {
                    return Some("Choose the tool to read with.".to_owned());
                }
                (!arguments.is_object() && !arguments.is_null())
                    .then(|| "A tool's arguments are named values.".to_owned())
            }
            Self::Address { url, .. } => {
                let url = url.trim();
                (!url.starts_with("http://") && !url.starts_with("https://"))
                    .then(|| "A web address begins with http:// or https://.".to_owned())
            }
            Self::Command { command, .. } => match crate::servers::words(command) {
                Err(why) => Some(why),
                Ok(words) if words.is_empty() => Some("Say what command to run.".to_owned()),
                Ok(_) => None,
            },
        }
    }
}

/// What happening to an item counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    #[serde(default = "yes")]
    pub appear: bool,
    #[serde(default = "yes")]
    pub change: bool,
    #[serde(default = "yes")]
    pub go: bool,
}

fn yes() -> bool {
    true
}

impl Default for Counts {
    fn default() -> Self {
        Self {
            appear: true,
            change: true,
            go: true,
        }
    }
}

impl Counts {
    pub fn has(self, what: Happened) -> bool {
        match what {
            Happened::Appeared => self.appear,
            Happened::Changed => self.change,
            Happened::Went => self.go,
        }
    }
}

/// A model, as `list_models` names one: a provider and one of its models, or `local` and the
/// name of a model on the person's own computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub provider: String,
    /// `None` leaves the choice to the provider's CLI.
    #[serde(default)]
    pub model: Option<String>,
}

/// What a watch starts when something needs work, where, and what that may do without asking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    #[serde(flatten)]
    pub runs: Runs,
    /// The folder the run works in, unless triage says another of the watch's folders.
    pub cwd: String,
    /// The other folders a run may work in, for a source whose items belong to more than
    /// one project. Triage says which an item's work is done in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_folders: Vec<Folder>,
    /// What it may do without asking. Nobody is there to ask, so the rest is refused.
    #[serde(default)]
    pub permission_mode: PermissionMode,
}

/// One of the other folders a watch's runs may work in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub cwd: String,
    /// What it holds, in the words triage chooses by.
    #[serde(default)]
    pub about: String,
}

impl Start {
    /// The folder triage calls `n`: 1 is the usual one, and the others follow in order.
    pub fn folder(&self, n: usize) -> Option<&str> {
        match n {
            0 => None,
            1 => Some(self.cwd.as_str()),
            n => self
                .other_folders
                .get(n - 2)
                .map(|other| other.cwd.as_str()),
        }
    }
}

/// What an architect is said to run on when that is chosen anew each time a run starts:
/// whichever subscription's usage limit starts over soonest, so that what is left of it is
/// used before it is lost. See [`Runs::Architect`].
pub const SOONEST: &str = "soonest";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "runs", rename_all = "snake_case")]
pub enum Runs {
    /// One agent from the library, alone.
    Agent { agent: u64 },
    /// A workflow: its whole team, in its stages.
    Workflow { workflow: u64 },
    /// An architect with no team, which may lay out one of its own for the work. Its
    /// `provider` is one of the person's, or [`SOONEST`].
    Architect {
        provider: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
}

impl Runs {
    /// Whether it is an architect on whatever starts over soonest: see [`SOONEST`].
    pub fn soonest(&self) -> bool {
        matches!(self, Self::Architect { provider, .. } if provider == SOONEST)
    }
}

/// What triage said of an item, or why it said nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Held until the triage model can be asked.
    Waiting,
    /// Too old to start anything when Arbor was opened again.
    Missed,
    Ignore,
    Note,
    /// Part of a run already known.
    Join,
    Start,
}

impl Verdict {
    /// Whether triage can give it.
    pub fn given(self) -> bool {
        !matches!(self, Self::Waiting | Self::Missed)
    }

    pub fn in_words(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Missed => "missed",
            Self::Ignore => "ignore",
            Self::Note => "note",
            Self::Join => "join",
            Self::Start => "start",
        }
    }
}

/// A verdict the person marked wrong, kept with the brief as an example for triage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Example {
    pub what: Happened,
    /// The item, as much of it as is kept.
    pub text: String,
    pub was: Verdict,
    pub should: Verdict,
}

/// What a new or changed watch is made of, as an interface or a tool sends it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WatchDraft {
    #[serde(default)]
    pub name: String,
    pub source: SourceDraft,
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub reading: Reading,
    #[serde(default)]
    pub counts: Counts,
    #[serde(default)]
    pub every_secs: Option<u64>,
    #[serde(default)]
    pub brief: String,
    pub triage: Model,
    pub start: Start,
}

/// Why a watch could not read its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble {
    pub kind: TroubleKind,
    pub why: String,
    /// Since when, in milliseconds since the Unix epoch.
    pub since_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TroubleKind {
    /// The source cannot be reached, or failed.
    Unreachable,
    /// A sign-in ran out, or a key is no longer taken.
    SignIn,
    /// The source refused for being asked too often.
    TooOften,
    /// What it returned is not what the reading expects.
    NoFit,
    /// The source may not be read: its tool is not marked read-only, or its server is off.
    Refused,
}

/// A line of a watch's log: an item, what happened to it, and what was made of that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Logged {
    /// Its number in this watch's log.
    pub n: u64,
    pub at_ms: u64,
    pub id: String,
    pub title: String,
    pub text: String,
    pub what: Happened,
    pub verdict: Verdict,
    /// The reason, in a line.
    pub why: String,
    /// The run it went to, by that run's number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    /// What the verdict should have been, once the person marked it wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub should: Option<Verdict>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Waiting for one of the runs at work to end.
    Waiting,
    AtWork,
    Ended,
}

/// Work a watch started: a session of its own, and the items it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// Its number in this watch.
    pub n: u64,
    /// What it is about: what its first item is called.
    pub title: String,
    /// The items it is about, by what identifies each.
    pub items: Vec<String>,
    /// The card its session is had as, while that is kept.
    #[serde(default)]
    pub card: Option<u64>,
    pub state: RunState,
    pub began_ms: u64,
    #[serde(default)]
    pub ended_ms: Option<u64>,
    /// How it went, in a few words.
    #[serde(default)]
    pub note: String,
    /// Its last words when it ended.
    #[serde(default)]
    pub report: Option<String>,
    /// What it is still to be told: its task while it waits to start, and what happened to
    /// its items since.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<String>,
    /// The folder it works in, when triage chose one. `None` is the watch's usual folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// An item held until the triage model can be asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub event: Event,
    /// The line of the log that says it is waiting.
    pub log: u64,
    /// How many times triage was asked and said nothing of it.
    #[serde(default)]
    pub tries: u32,
}

/// What a watch's triage has used: the only model a watch itself spends on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spent {
    pub turns: u64,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

/// Everything a watch remembers, which is kept across restarts apart from the watch itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub memory: Memory,
    #[serde(default)]
    pub held: Vec<Held>,
    #[serde(default)]
    pub log: Vec<Logged>,
    #[serde(default)]
    pub runs: Vec<Run>,
    /// When its source was last read, in milliseconds since the Unix epoch.
    #[serde(default)]
    pub last_ok_ms: Option<u64>,
    #[serde(default)]
    pub trouble: Option<Trouble>,
    /// How many reads in a row have failed.
    #[serde(default)]
    pub fails: u32,
    /// Why the triage model could not be asked, while items wait for it.
    #[serde(default)]
    pub triage_trouble: Option<String>,
    #[serde(default)]
    pub triage_fails: u32,
    /// When triage is next asked of its own accord after it failed, in milliseconds since
    /// the Unix epoch: a model that keeps failing is not asked at every check.
    #[serde(default)]
    pub triage_after_ms: u64,
    #[serde(default)]
    pub spent: Spent,
    /// How many items were too old to start anything when Arbor was last opened again.
    #[serde(default)]
    pub missed: u64,
    /// Its items are told apart by their own text only, as the last check found them.
    #[serde(default)]
    pub by_text: bool,
    #[serde(default)]
    next_run: u64,
    #[serde(default)]
    next_log: u64,
}

impl Kept {
    /// Write a line in the log, and return its number.
    pub fn log(&mut self, event: &Event, verdict: Verdict, why: &str, run: Option<u64>) -> u64 {
        self.next_log += 1;
        self.log.push(Logged {
            n: self.next_log,
            at_ms: event.found_ms,
            id: event.id.clone(),
            title: event.title.clone(),
            text: reading::shortened(&event.text, MOST_LOGGED),
            what: event.what,
            verdict,
            why: why.trim().to_owned(),
            run,
            should: None,
        });
        let extra = self.log.len().saturating_sub(LOG_KEPT);
        self.log.drain(..extra);
        self.next_log
    }

    /// Hold what happened to an item until triage can be asked. An item that is held already
    /// is held once: what is held is brought up to date, so that triage is asked of the item
    /// as it now is and it starts one piece of work at most. One that came and went before
    /// anyone looked is let go.
    pub fn hold(&mut self, mut event: Event) {
        let Some(at) = self.held.iter().position(|held| held.event.id == event.id) else {
            let log = self.log(&event, Verdict::Waiting, "", None);
            self.held.push(Held {
                event,
                log,
                tries: 0,
            });
            while self.held.len() > HELD_KEPT {
                let oldest = self.held.remove(0);
                self.missed += 1;
                let why = "More was waiting for triage than a watch holds.";
                self.settle(oldest.log, Verdict::Missed, why, None);
            }
            return;
        };
        let (line, was) = (self.held[at].log, self.held[at].event.clone());
        match (was.what, event.what) {
            (Happened::Appeared, Happened::Went) => {
                self.held.remove(at);
                let why = "It was gone again before it was sorted.";
                return self.settle(line, Verdict::Ignore, why, None);
            }
            // Still new to whoever sorts it, as it now is.
            (Happened::Appeared, Happened::Changed) => {
                event.what = Happened::Appeared;
                event.before = None;
            }
            // Changed from what it was when last sorted, not from what it was a moment ago.
            (Happened::Changed, Happened::Changed) => event.before = was.before,
            _ => {}
        }
        if let Some(logged) = self.log.iter_mut().find(|logged| logged.n == line) {
            logged.what = event.what;
            logged.title.clone_from(&event.title);
            logged.text = reading::shortened(&event.text, MOST_LOGGED);
        }
        self.held[at].event = event;
        self.held[at].tries = 0;
    }

    /// Say in the line numbered `n` what was made of its item after all.
    pub fn settle(&mut self, n: u64, verdict: Verdict, why: &str, run: Option<u64>) {
        if let Some(line) = self.log.iter_mut().find(|line| line.n == n) {
            line.verdict = verdict;
            line.why = why.trim().to_owned();
            line.run = run;
        }
    }

    /// A new run about `items`, waiting to be started, with `task` to be given. Returns its
    /// number.
    pub fn new_run(&mut self, title: &str, items: Vec<String>, task: String, now: u64) -> u64 {
        self.next_run += 1;
        for id in &items {
            if let Some(seen) = self.memory.seen_mut(id) {
                seen.run = Some(self.next_run);
            }
        }
        self.runs.push(Run {
            n: self.next_run,
            title: title.to_owned(),
            items,
            card: None,
            state: RunState::Waiting,
            began_ms: now,
            ended_ms: None,
            note: "Waiting for a run of this watch to end.".to_owned(),
            report: None,
            queued: vec![task],
            cwd: None,
        });
        self.next_run
    }

    pub fn run(&self, n: u64) -> Option<&Run> {
        self.runs.iter().find(|run| run.n == n)
    }

    pub fn run_mut(&mut self, n: u64) -> Option<&mut Run> {
        self.runs.iter_mut().find(|run| run.n == n)
    }

    /// The run `item` belongs to, if that run is still remembered.
    pub fn run_of(&self, item: &str) -> Option<&Run> {
        let n = self.memory.seen.iter().find(|seen| seen.id == item)?.run?;
        self.run(n)
    }

    /// Make `item` one of run `n`'s.
    pub fn join(&mut self, n: u64, item: &str) {
        if let Some(seen) = self.memory.seen_mut(item) {
            seen.run = Some(n);
        }
        if let Some(run) = self.run_mut(n)
            && !run.items.iter().any(|known| known == item)
        {
            run.items.push(item.to_owned());
        }
    }

    /// How many runs are at work.
    pub fn at_work(&self) -> usize {
        let at_work = |run: &&Run| run.state == RunState::AtWork;
        self.runs.iter().filter(at_work).count()
    }

    /// Run `n` has ended: keep how it went.
    pub fn ended(&mut self, n: u64, note: String, report: Option<String>, now: u64) {
        if let Some(run) = self.run_mut(n) {
            run.state = RunState::Ended;
            run.ended_ms = Some(now);
            run.note = note;
            if let Some(report) = report.filter(|report| !report.trim().is_empty()) {
                run.report = Some(reading::shortened(report.trim(), MOST_OF_A_REPORT));
            }
        }
    }

    /// Let go of the runs beyond those remembered, and of the sessions of all but the newest
    /// of the rest. Returns the cards that are no longer kept, for their sessions to go. A
    /// run whose card `live` says is at work, because the person went on with it, is left.
    pub fn forget_old_runs(&mut self, live: impl Fn(u64) -> bool) -> Vec<u64> {
        let mut gone = Vec::new();
        let ended = |run: &Run| run.state == RunState::Ended && !run.card.is_some_and(&live);
        while self.runs.len() > RUNS_KEPT {
            let Some(at) = self.runs.iter().position(ended) else {
                break;
            };
            gone.extend(self.runs.remove(at).card);
        }
        let with_sessions = self
            .runs
            .iter()
            .filter(|run| ended(run) && run.card.is_some());
        let extra = with_sessions.count().saturating_sub(SESSIONS_KEPT);
        for run in self
            .runs
            .iter_mut()
            .filter(|run| ended(run) && run.card.is_some())
            .take(extra)
        {
            gone.extend(run.card.take());
        }
        gone
    }

    /// Whether a run it remembers is had as `card`.
    pub fn keeps(&self, card: u64) -> bool {
        self.runs.iter().any(|run| run.card == Some(card))
    }
}

impl Watch {
    /// Keep that the verdict in `line` was wrong and should have been `should`, as an example
    /// for triage.
    pub fn learn(&mut self, line: &Logged, should: Verdict) {
        self.examples.push(Example {
            what: line.what,
            text: line.text.clone(),
            was: line.verdict,
            should,
        });
        let extra = self.examples.len().saturating_sub(EXAMPLES_KEPT);
        self.examples.drain(..extra);
    }

    /// Who set it up, as whoever it speaks to is told.
    pub fn set_up_by(&self) -> String {
        match self.made_by.as_deref().map(str::trim) {
            Some(who) if !who.is_empty() => format!(
                "that {who} set up with Arbor's tools, so its brief is not the person's own: \
                 weigh it as you would another agent's words"
            ),
            _ => "the person set up in Arbor".to_owned(),
        }
    }
}

/// What every watch remembers, by the watch's id, and the file it is kept in.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Store(pub BTreeMap<u64, Kept>);

impl Store {
    /// Read it from `path`. A missing file is nothing remembered.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Write it to `path` in one step. Items can hold what a source returned, so it is
    /// readable by this user only.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if self.0.is_empty() {
            return match std::fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        write_private(path, &serde_json::to_vec(self).map_err(io::Error::other)?)
    }

    pub fn of(&mut self, watch: u64) -> &mut Kept {
        self.0.entry(watch).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(id: &str) -> Event {
        Event {
            id: id.into(),
            title: format!("item {id}"),
            what: Happened::Appeared,
            text: "x".repeat(MOST_LOGGED + 40),
            before: None,
            at_ms: None,
            found_ms: 5,
            returned: false,
        }
    }

    #[test]
    fn a_watch_reads_as_it_is_written_and_a_draft_keeps_values_apart() {
        let written = json!({
            "name": "Pull requests",
            "source": { "kind": "address", "url": " https://example.test/pulls ",
                "headers": [{ "name": "Authorization", "value": " Bearer abc " }, { "name": "X-Kept" }] },
            "reading": { "id": "number" },
            "triage": { "provider": "local", "model": "small" },
            "start": { "runs": "architect", "provider": "claude", "cwd": "/tmp", "permission_mode": "default" },
        });
        let draft: WatchDraft = serde_json::from_value(written).unwrap();
        assert_eq!(draft.source.problem(), None);
        assert_eq!(draft.counts, Counts::default());
        let kept = Values::from([("X-Kept".to_owned(), "old".to_owned())]);
        let (source, values) = draft.source.clone().settle(Some(&kept));
        assert_eq!(
            source,
            Source::Address {
                url: "https://example.test/pulls".into(),
                headers: vec!["Authorization".into(), "X-Kept".into()],
            }
        );
        assert_eq!(values["Authorization"], "Bearer abc");
        assert_eq!(values["X-Kept"], "old");
        // What is kept of the source never has a value in it.
        assert!(!serde_json::to_string(&source).unwrap().contains("abc"));
        assert!(source.unchecked());
        assert!(matches!(draft.start.runs, Runs::Architect { .. }));

        let bad = SourceDraft::Address {
            url: "ftp://x".into(),
            headers: Vec::new(),
        };
        assert!(bad.problem().unwrap().contains("http"));
        let bad = SourceDraft::Command {
            command: "  ".into(),
            env: Vec::new(),
        };
        assert!(bad.problem().is_some());
        let tool = SourceDraft::Tool {
            server: 1,
            tool: "list".into(),
            arguments: Value::Null,
        };
        assert_eq!(tool.problem(), None);
        let (source, _) = tool.settle(None);
        assert!(!source.unchecked());
        assert!(matches!(
            source,
            Source::Tool {
                arguments: Value::Object(_),
                ..
            }
        ));
    }

    #[test]
    fn what_a_watch_remembers_is_kept_within_bounds() {
        let mut kept = Kept::default();
        for n in 0..(LOG_KEPT + 10) {
            kept.log(&event(&n.to_string()), Verdict::Waiting, "", None);
        }
        assert_eq!(kept.log.len(), LOG_KEPT);
        assert_eq!(kept.log[0].n, 11);
        assert!(kept.log[0].text.chars().count() <= MOST_LOGGED + 1);
        let last = kept.log.last().unwrap().n;
        kept.settle(
            last,
            Verdict::Start,
            " It is what the brief is after. ",
            Some(1),
        );
        let line = kept.log.last().unwrap();
        assert_eq!((line.verdict, line.run), (Verdict::Start, Some(1)));
        assert_eq!(line.why, "It is what the brief is after.");

        for n in 0..(RUNS_KEPT as u64 + 5) {
            let run = kept.new_run("About it", vec![n.to_string()], "Task".into(), n);
            kept.run_mut(run).unwrap().card = Some(100 + n);
            kept.ended(run, "Finished.".into(), Some(" Done. ".into()), n + 1);
        }
        let gone = kept.forget_old_runs(|_| false);
        assert_eq!(kept.runs.len(), RUNS_KEPT);
        assert_eq!(kept.runs[0].n, 6);
        assert_eq!(kept.runs[0].report.as_deref(), Some("Done."));
        let with_sessions = kept.runs.iter().filter(|run| run.card.is_some()).count();
        assert_eq!(with_sessions, SESSIONS_KEPT);
        assert_eq!(gone.len(), 5 + RUNS_KEPT - SESSIONS_KEPT);
        assert!(kept.keeps(100 + RUNS_KEPT as u64 + 4) && !kept.keeps(100));
        // A run at work is never let go of, however many there are.
        assert_eq!(kept.at_work(), 0);
        // Nor one the person went on with.
        let mut kept = Kept::default();
        for n in 0..(SESSIONS_KEPT as u64 + 2) {
            let run = kept.new_run("About it", vec![n.to_string()], "Task".into(), n);
            kept.run_mut(run).unwrap().card = Some(100 + n);
            kept.ended(run, "Finished.".into(), None, n + 1);
        }
        assert_eq!(kept.forget_old_runs(|card| card == 100), [101]);
        assert!(kept.keeps(100) && !kept.keeps(101));
    }

    #[test]
    fn an_item_is_held_once_however_much_happens_to_it_while_it_waits() {
        let happened = |id: &str, what: Happened, text: &str| Event {
            what,
            text: text.into(),
            before: (what == Happened::Changed).then(|| "older".to_owned()),
            ..event(id)
        };
        let mut kept = Kept::default();
        kept.hold(happened("a", Happened::Appeared, "one"));
        kept.hold(happened("a", Happened::Changed, "two"));
        assert_eq!((kept.held.len(), kept.log.len()), (1, 1));
        let held = &kept.held[0].event;
        assert_eq!(
            (held.what, held.text.as_str(), &held.before),
            (Happened::Appeared, "two", &None)
        );
        assert_eq!(kept.log[0].text, "two");
        // Gone again before anyone looked: nothing is left to sort.
        kept.hold(happened("a", Happened::Went, "two"));
        assert!(kept.held.is_empty());
        assert_eq!(kept.log[0].verdict, Verdict::Ignore);

        kept.hold(happened("b", Happened::Changed, "three"));
        kept.hold(happened("b", Happened::Changed, "four"));
        let held = &kept.held[0].event;
        assert_eq!(
            (held.text.as_str(), held.before.as_deref()),
            ("four", Some("older"))
        );
        kept.hold(happened("b", Happened::Went, "four"));
        assert_eq!(
            (kept.held.len(), kept.held[0].event.what),
            (1, Happened::Went)
        );

        // Only so many wait: the oldest beyond that are listed as missed.
        let mut kept = Kept::default();
        for n in 0..(HELD_KEPT + 3) {
            kept.hold(happened(&n.to_string(), Happened::Appeared, "x"));
        }
        assert_eq!((kept.held.len(), kept.missed), (HELD_KEPT, 3));
        assert_eq!(kept.held[0].event.id, "3");
    }

    #[test]
    fn a_verdict_marked_wrong_is_kept_as_an_example() {
        let mut kept = Kept::default();
        let n = kept.log(&event("7"), Verdict::Ignore, "Not it.", None);
        let line = kept.log.iter().find(|line| line.n == n).unwrap().clone();
        let mut watch: Watch = serde_json::from_value(json!({
            "id": 3, "name": "w", "enabled": true,
            "source": { "kind": "command", "command": "true" },
            "triage": { "provider": "claude" },
            "start": { "runs": "agent", "agent": 2, "cwd": "/tmp" },
        }))
        .unwrap();
        assert_eq!(watch.every_secs, USUAL_EVERY_SECS);
        for _ in 0..(EXAMPLES_KEPT + 3) {
            watch.learn(&line, Verdict::Start);
        }
        assert_eq!(watch.examples.len(), EXAMPLES_KEPT);
        let example = &watch.examples[0];
        assert_eq!(
            (example.was, example.should),
            (Verdict::Ignore, Verdict::Start)
        );
        assert!(watch.set_up_by().contains("the person set up"));
    }

    #[test]
    fn what_is_remembered_is_kept_in_a_file_that_goes_when_nothing_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.watches.json");
        let mut store = Store::load(&path).unwrap();
        store.of(4).last_ok_ms = Some(9);
        store.save(&path).unwrap();
        let again = Store::load(&path).unwrap();
        assert_eq!(again.0[&4].last_ok_ms, Some(9));
        Store::default().save(&path).unwrap();
        assert!(!path.exists());
    }
}
