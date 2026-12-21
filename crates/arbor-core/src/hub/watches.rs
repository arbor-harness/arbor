//! Watches as the application runs them: see [`crate::watch`].
//!
//! Every second the watches that are due are checked: each reads its source with no model,
//! on a task of its own, and what comes back is compared with what the watch remembers. A
//! read that fails says why on the watch's row and is tried again after a wait that grows;
//! it is never taken as the source being empty.
//!
//! What a check found goes to the watch's triage model in one turn. Items wait while that
//! model cannot be reached, and none is dropped. What triage says is to be worked on becomes
//! a run: a card kept off the board that belongs to the watch, as a schedule's run belongs to
//! its schedule, with nobody there to ask, so that whatever its agent asks leave for beyond
//! what the watch allows is refused. A run is told what happens to its items later: at once
//! if it has ended and is continued, and when its agent next pauses if it is at work.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use super::jobs::{REFUSED, TEAM_DEADLINE_SECS, kept as kept_step, used};
use super::{Caller, Change, Message, State, answer_counted, now_ms};
use crate::agent::{AgentSpec, PermissionMode, Provider, ProviderStatus};
use crate::board::{CardDraft, TeamDesign};
use crate::event::{AgentEvent, NoticeLevel, TextKind, TurnOutcome};
use crate::local::chat;
use crate::outside;
use crate::servers::{Values, at_home, home, words};
use crate::watch::read::{self, Failure, Read, Resolved};
use crate::watch::reading::{Is, Item, Reading, STATUS, Test, shortened};
use crate::watch::setup::{self, Proposed};
use crate::watch::triage::{self, Answer};
use crate::watch::{
    A_DAY_MS, Event, Held, Kept, LEAST_EVERY_SECS, Logged, MOST_EVERY_SECS, Model, RUNS_AT_ONCE,
    Run, RunState, Runs, Source, SourceDraft, Spent, Store, Trouble, TroubleKind, USUAL_EVERY_SECS,
    Verdict, Watch, WatchDraft,
};

/// How long after it is made, switched on or changed a watch first checks, and how long after
/// Arbor starts, in milliseconds.
const FIRST_CHECK_MS: u64 = 2_000;
/// How long the triage model has for its one turn.
const TRIAGE_DEADLINE: Duration = Duration::from_secs(180);
/// How long a model has to work out a reading.
pub(super) const SETUP_DEADLINE: Duration = Duration::from_secs(240);
/// The longest a watch waits between two tries of a source that fails, and of one that
/// refuses for being asked too often, in milliseconds.
const SLOWEST_MS: u64 = 15 * 60 * 1000;
const SLOWEST_REFUSED_MS: u64 = 60 * 60 * 1000;
/// How many times triage may say nothing of an item before it is noted and let go.
const MOST_TRIES: u32 = 3;
/// How often, at most, what a watch remembers is written down when nothing happened but
/// another check, in milliseconds.
const SAVED_EVERY_MS: u64 = 5 * 60 * 1000;
/// How many lines of its log an interface is sent with a watch.
const LOG_SHOWN: usize = 120;
/// The most a model may write in one turn of triage, in tokens.
const MOST_TOKENS: u32 = 4_096;

/// A watch as an interface is shown it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WatchView {
    #[serde(flatten)]
    pub watch: Watch,
    /// Its source in words.
    pub from: String,
    /// When it next checks, in milliseconds since the Unix epoch. `None` while switched off.
    pub next_check_ms: Option<u64>,
    /// It is reading its source now.
    pub checking: bool,
    /// Its triage model is being asked now.
    pub sorting: bool,
    /// The first check has been made, so what is new from here on is news.
    pub settled: bool,
    pub last_ok_ms: Option<u64>,
    pub trouble: Option<Trouble>,
    pub triage_trouble: Option<String>,
    /// How many items wait for triage.
    pub waiting: usize,
    /// How many items are there now.
    pub here: usize,
    pub by_text: bool,
    pub missed: u64,
    pub spent: Spent,
    pub runs: Vec<Run>,
    pub log: Vec<Logged>,
}

/// One tool a watch may read with, as an interface is shown it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WatchTool {
    pub name: String,
    pub description: String,
    /// What it takes as arguments.
    pub schema: Value,
}

/// What trying a source brought back, for the person to see before a watch is saved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WatchTry {
    /// The items found, each with what identifies it.
    pub items: Vec<Item>,
    /// How many entries the source returned, before any condition.
    pub entries: usize,
    pub list: bool,
    /// Nothing identifies an item but its own text, so a change cannot be told from a new one.
    pub by_text: bool,
    /// The read stopped at the most a check takes in.
    pub cut: bool,
    /// What the source returned, as much of it as is kept.
    pub sample: String,
    pub problem: Option<String>,
    /// The reading a model worked out, when one was asked to.
    pub proposed: Option<Proposed>,
}

/// A run of a watch at work.
pub(super) struct WatchJob {
    watch: u64,
    /// The run's number in its watch.
    run: u64,
    since_ms: u64,
    steps: Vec<String>,
    /// Its last words so far.
    report: String,
    /// The person stopped it.
    stopped: bool,
}

/// What the application keeps about watches while it runs.
pub(super) struct Watching {
    /// What each watch remembers, and the file that is kept in.
    kept: Store,
    path: PathBuf,
    /// It changed since it was last written down, and when that was.
    unsaved: bool,
    saved_ms: u64,
    /// When each switched-on watch next checks, in milliseconds since the Unix epoch.
    due: HashMap<u64, u64>,
    /// The checks and the turns of triage under way, each by the number it was started as.
    reading: HashMap<u64, u64>,
    sorting: HashMap<u64, u64>,
    serial: u64,
    /// The watches the person asked to have checked now, until that check is over.
    by_hand: HashSet<u64>,
    /// The runs at work, by the card each is had as.
    jobs: HashMap<u64, WatchJob>,
    /// Something an interface shows changed since the last flush.
    pub(super) dirty: bool,
}

impl Watching {
    /// What is remembered in the file beside the board at `store`. One that cannot be read is
    /// moved aside and said so in `warnings`: its watches start again from what is there now.
    pub(super) fn open(store: &Path, fresh: bool, warnings: &mut Vec<String>) -> Self {
        let path = store.with_extension("watches.json");
        if fresh {
            // It belongs with a board that could not be read, and is kept with it.
            let aside = path.with_extension(format!("damaged-{}.json", now_ms()));
            let _ = std::fs::rename(&path, aside);
        }
        let kept = Store::load(&path).unwrap_or_else(|error| {
            let aside = path.with_extension(format!("damaged-{}.json", now_ms()));
            let _ = std::fs::rename(&path, aside);
            warnings.push(format!(
                "What your watches remembered could not be read ({error}), so each takes what \
                 is there now as seen."
            ));
            Store::default()
        });
        Self {
            kept,
            path,
            unsaved: false,
            saved_ms: now_ms(),
            due: HashMap::new(),
            reading: HashMap::new(),
            sorting: HashMap::new(),
            serial: 0,
            by_hand: HashSet::new(),
            jobs: HashMap::new(),
            dirty: false,
        }
    }

    /// Something changed that is worth writing down now and showing.
    fn changed(&mut self) {
        self.unsaved = true;
        self.saved_ms = 0;
        self.dirty = true;
    }
}

/// An empty folder for a model that is only asked something: there is nothing in it to read.
fn nowhere() -> PathBuf {
    let folder = std::env::temp_dir().join("arbor-triage");
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// What a model said in one turn, and what that took.
#[derive(Debug)]
pub(super) struct Said {
    pub(super) text: String,
    tokens_in: u64,
    tokens_out: u64,
}

/// A model that can be asked one thing, with nothing to act with: a model on the person's
/// own computer, asked directly and offered no tools, or a CLI's.
#[derive(Clone)]
pub(super) enum Asker {
    Local {
        http: reqwest::Client,
        at: chat::Endpoint,
        effort: Option<String>,
    },
    Cli {
        provider: Arc<dyn Provider>,
        spec: AgentSpec,
    },
}

impl Asker {
    pub(super) async fn ask(self, prompt: String, deadline: Duration) -> Result<Said, String> {
        match self {
            Self::Local { http, at, effort } => {
                let _place = chat::place(&at).await;
                let messages = [json!({ "role": "user", "content": prompt })];
                let ask = chat::Ask {
                    messages: &messages,
                    tools: &[],
                    most_tokens: MOST_TOKENS,
                    effort: effort.as_deref(),
                    plain: false,
                };
                let mut unheard = |_: chat::Piece<'_>| {};
                let reply =
                    tokio::time::timeout(deadline, chat::complete(&http, &at, ask, &mut unheard))
                        .await
                        .map_err(|_| {
                            format!("it did not answer within {} seconds", deadline.as_secs())
                        })?
                        .map_err(|failure| failure.to_string())?;
                Ok(Said {
                    text: reply.text,
                    tokens_in: reply.tokens_in.unwrap_or(0),
                    tokens_out: reply.tokens_out.unwrap_or(0),
                })
            }
            Self::Cli { provider, spec } => {
                let never = std::future::pending::<()>();
                match answer_counted(provider, spec, prompt, deadline, never).await {
                    Some(Ok((text, tokens_in, tokens_out))) => Ok(Said {
                        text,
                        tokens_in,
                        tokens_out,
                    }),
                    Some(Err(why)) => Err(why),
                    None => Err("it was called off".to_owned()),
                }
            }
        }
    }
}

impl State {
    // ------------------------------------------------------------------ making and changing

    /// Why `draft` cannot be a watch, if it cannot.
    fn watch_problem(&self, draft: &WatchDraft) -> Option<String> {
        if let Some(problem) = draft.source.problem().or_else(|| draft.reading.problem()) {
            return Some(problem);
        }
        if let SourceDraft::Tool { server, .. } = &draft.source
            && self.board.server(*server).is_none()
        {
            return Some("Choose one of your tool servers to read from.".to_owned());
        }
        if draft
            .every_secs
            .is_some_and(|every| every < LEAST_EVERY_SECS)
        {
            return Some(format!(
                "A watch checks every {LEAST_EVERY_SECS} seconds at the most often."
            ));
        }
        if draft
            .every_secs
            .is_some_and(|every| every > MOST_EVERY_SECS)
        {
            return Some("A watch checks once a day at the least often.".to_owned());
        }
        if draft.triage.provider.trim().is_empty() {
            return Some("Choose the model that sorts what the watch finds.".to_owned());
        }
        match &draft.start.runs {
            Runs::Agent { agent } if self.board.agent(*agent).is_none() => {
                return Some("Choose the agent to start, from your library.".to_owned());
            }
            Runs::Workflow { workflow } if self.board.workflow(*workflow).is_none() => {
                return Some("Choose the workflow to start.".to_owned());
            }
            Runs::Architect { provider, .. } if provider.trim().is_empty() => {
                return Some("Choose what the architect runs on.".to_owned());
            }
            _ => {}
        }
        let cwd = draft.start.cwd.trim();
        if cwd.is_empty() {
            return Some("Choose the folder its runs work in.".to_owned());
        }
        if !Path::new(cwd).is_dir() {
            return Some(format!("The folder {cwd} does not exist."));
        }
        for other in &draft.start.other_folders {
            let cwd = other.cwd.trim();
            if !Path::new(cwd).is_dir() {
                return Some(format!("The folder {cwd} does not exist."));
            }
            if other.about.trim().is_empty() {
                return Some(format!(
                    "Say what {cwd} holds, so that work can be told apart from the other folders'."
                ));
            }
        }
        None
    }

    /// Why a watch made or changed by `maker`, who is not the person, stays switched off
    /// until the person switches it on, if it does: `maker` is who, and what they may
    /// themselves do without asking.
    fn watch_held(
        &self,
        watch: &Watch,
        maker: Option<&(String, PermissionMode)>,
    ) -> Option<String> {
        let (who, leave) = maker?;
        match &watch.source {
            Source::Command { .. } => Some(format!(
                "It was set up or changed by {who}, and it runs a command on this computer. \
                 Arbor cannot tell that a command only reads, so it runs only once you have \
                 looked at it and switched it on."
            )),
            Source::Address { .. } => Some(format!(
                "It was set up or changed by {who}, and it reads a web address. Arbor cannot \
                 tell what answers there, so it runs only once you have looked at it and \
                 switched it on."
            )),
            Source::Tool { .. } if watch.start.permission_mode.reach() > leave.reach() => {
                Some(format!(
                    "It was set up or changed by {who}, and lets what it starts do more without \
                     asking than {who} may. It runs only once you have looked at it and switched \
                     it on."
                ))
            }
            Source::Tool { .. } => None,
        }
    }

    /// Make a watch. `maker` is who made it and what they may do without asking, when that is
    /// not the person. Returns its id.
    pub(super) fn create_watch(
        &mut self,
        draft: WatchDraft,
        maker: Option<(String, PermissionMode)>,
    ) -> Result<u64, String> {
        if let Some(problem) = self.watch_problem(&draft) {
            return Err(problem);
        }
        let id = self.board.new_server_id();
        let (source, values) = draft.source.settle(None);
        let mut watch = Watch {
            id,
            name: match draft.name.trim() {
                "" => "Watch".to_owned(),
                name => name.to_owned(),
            },
            source,
            words: draft.words.trim().to_owned(),
            reading: draft.reading,
            counts: draft.counts,
            every_secs: draft.every_secs.unwrap_or(USUAL_EVERY_SECS),
            brief: draft.brief.trim().to_owned(),
            triage: draft.triage,
            start: draft.start,
            enabled: true,
            made_by: maker.as_ref().map(|(who, _)| who.clone()),
            maker: None,
            held: None,
            examples: Vec::new(),
        };
        watch.start.cwd = watch.start.cwd.trim().to_owned();
        for other in &mut watch.start.other_folders {
            other.cwd = other.cwd.trim().to_owned();
            other.about = other.about.trim().to_owned();
        }
        watch.held = self.watch_held(&watch, maker.as_ref());
        watch.enabled = watch.held.is_none();
        self.board.watches.push(watch);
        self.secrets_dirty |= self.secrets.set(id, values);
        self.board_dirty = true;
        self.watching.kept.0.remove(&id);
        self.watch_due_soon(id);
        self.watching.changed();
        Ok(id)
    }

    /// Change everything a watch is made of. What it has seen is forgotten when where it reads
    /// or how it reads changed: what is there then counts as seen. Its log, its runs and the
    /// examples it was given stay.
    pub(super) fn change_watch(
        &mut self,
        id: u64,
        draft: WatchDraft,
        maker: Option<(String, PermissionMode)>,
    ) -> Result<(), String> {
        let Some(was) = self.board.watch(id).cloned() else {
            return Err("That watch no longer exists.".to_owned());
        };
        if let Some(problem) = self.watch_problem(&draft) {
            return Err(problem);
        }
        // What was kept to send along goes on being sent to where it was sent: to the same
        // kind of source when the person changes it, and only to the very same address or
        // command when anyone else does. A key never follows its name somewhere new.
        let same_place = match (&draft.source, &was.source) {
            (SourceDraft::Address { url, .. }, Source::Address { url: old, .. }) => {
                maker.is_none() || url.trim() == old
            }
            (SourceDraft::Command { command, .. }, Source::Command { command: old, .. }) => {
                maker.is_none() || command.trim() == old
            }
            _ => false,
        };
        let kept = self.secrets.of(id).filter(|_| same_place);
        let (source, values) = draft.source.settle(kept);
        let mut watch = Watch {
            name: match draft.name.trim() {
                "" => was.name.clone(),
                name => name.to_owned(),
            },
            source,
            words: draft.words.trim().to_owned(),
            reading: draft.reading,
            counts: draft.counts,
            every_secs: draft.every_secs.unwrap_or(was.every_secs),
            brief: draft.brief.trim().to_owned(),
            triage: draft.triage,
            start: draft.start,
            // The person's change makes it theirs again.
            made_by: maker.as_ref().map(|(who, _)| who.clone()),
            maker: was.maker.filter(|_| maker.is_some()),
            ..was.clone()
        };
        watch.start.cwd = watch.start.cwd.trim().to_owned();
        for other in &mut watch.start.other_folders {
            other.cwd = other.cwd.trim().to_owned();
            other.about = other.about.trim().to_owned();
        }
        match self.watch_held(&watch, maker.as_ref()) {
            Some(why) => {
                watch.held = Some(why);
                watch.enabled = false;
            }
            // Changed by the person, it is as they left it, and no longer held.
            None if maker.is_none() => watch.held = None,
            None => {}
        }
        let reads_anew = watch.source != was.source || watch.reading != was.reading;
        if let Some(saved) = self.board.watch_mut(id) {
            *saved = watch;
        }
        self.secrets_dirty |= self.secrets.set(id, values);
        self.board_dirty = true;
        if reads_anew {
            // A read of what it was, or a turn of triage on what that found, is no longer
            // this watch's: whatever it brings back is dropped.
            self.watching.reading.remove(&id);
            self.watching.sorting.remove(&id);
            let kept = self.watching.kept.of(id);
            kept.memory = Default::default();
            for held in std::mem::take(&mut kept.held) {
                let why = "The watch was changed before it was sorted.";
                kept.settle(held.log, Verdict::Ignore, why, None);
            }
            kept.trouble = None;
            kept.fails = 0;
            kept.triage_trouble = None;
            kept.triage_fails = 0;
            kept.triage_after_ms = 0;
        }
        self.watch_due_soon(id);
        self.watching.changed();
        Ok(())
    }

    /// Switch a watch on or off, as the person asked: only they do this.
    pub(super) fn set_watch_enabled(&mut self, id: u64, enabled: bool) {
        let Some(watch) = self.board.watch_mut(id) else {
            return;
        };
        watch.enabled = enabled;
        if enabled {
            // They have looked at it.
            watch.held = None;
        }
        self.board_dirty = true;
        self.watch_due_soon(id);
        self.watching.changed();
    }

    pub(super) fn delete_watch(&mut self, id: u64) -> bool {
        if !self.board.remove_watch(id) {
            return false;
        }
        self.forget_watches_gone();
        self.board_dirty = true;
        true
    }

    /// Stop the runs of watches that are no longer there, take away their cards, and let go
    /// of what they remembered and of what their sources were sent along.
    pub(super) fn forget_watches_gone(&mut self) {
        let there: Vec<u64> = self.board.watches.iter().map(|watch| watch.id).collect();
        self.watching.due.retain(|id, _| there.contains(id));
        self.watching.reading.retain(|id, _| there.contains(id));
        self.watching.sorting.retain(|id, _| there.contains(id));
        self.watching
            .jobs
            .retain(|_, job| there.contains(&job.watch));
        let before = self.watching.kept.0.len();
        self.watching.kept.0.retain(|id, _| there.contains(id));
        let cards: Vec<u64> = self
            .board
            .cards
            .iter()
            .filter(|card| card.watch.is_some_and(|id| !there.contains(&id)))
            .map(|card| card.id)
            .collect();
        for card in cards {
            self.remove_card(card);
        }
        self.secrets_dirty |= self.secrets.keep_only(&self.board.kept_for());
        if before != self.watching.kept.0.len() {
            self.watching.unsaved = true;
            self.watching.saved_ms = 0;
        }
        self.watching.dirty = true;
    }

    /// A watch was switched on or off by other than the person: it checks, or stops checking.
    pub(super) fn watch_switched(&mut self, id: u64) {
        self.watch_due_soon(id);
        self.watching.changed();
    }

    /// Switch off the watches that start what the caller has just changed (`agent` from the
    /// library, or `workflow`), named `what` as a sentence begins with it, and that let it
    /// do more without asking than the caller may: only the person switches them on again.
    pub(super) fn hold_watches(
        &mut self,
        caller: Caller,
        what: &str,
        agent: Option<u64>,
        workflow: Option<u64>,
    ) {
        let (who, leave) = self.watch_maker(caller);
        let starts = |watch: &Watch| match &watch.start.runs {
            Runs::Agent { agent: started } => Some(*started) == agent,
            Runs::Workflow { workflow: started } => {
                Some(*started) == workflow
                    || self.board.workflow(*started).is_some_and(|workflow| {
                        agent.is_some_and(|agent| workflow.team.library.contains(&agent))
                    })
            }
            Runs::Architect { .. } => false,
        };
        let wider: Vec<u64> = self
            .board
            .watches
            .iter()
            .filter(|watch| starts(watch) && watch.start.permission_mode.reach() > leave.reach())
            .map(|watch| watch.id)
            .collect();
        if wider.is_empty() {
            return;
        }
        for id in wider {
            if let Some(watch) = self.board.watch_mut(id) {
                watch.enabled = false;
                watch.held = Some(format!(
                    "{what} was changed by {who}, and this watch starts it with leave to do \
                     more without asking than {who} has. It runs only once you have looked at \
                     the change and switched it on."
                ));
            }
            self.watch_due_soon(id);
        }
        self.board_dirty = true;
        self.watching.changed();
        let text = format!(
            "{what} was changed by {who}. A watch starts it with leave to do more without \
             asking than {who} has, so it is switched off until you have looked at the change \
             and switch it on, under Watches."
        );
        self.notify(NoticeLevel::Info, &text);
    }

    /// Check a watch a moment from now if it is switched on, and not at all if it is off.
    fn watch_due_soon(&mut self, id: u64) {
        let on = self.board.watch(id).is_some_and(|watch| watch.enabled);
        match on {
            true => self.watching.due.insert(id, now_ms() + FIRST_CHECK_MS),
            false => self.watching.due.remove(&id),
        };
    }

    /// Arbor has started: every switched-on watch checks a moment from now, which is the
    /// check that takes in whatever came while it was closed. A run that was at work when it
    /// closed did not finish.
    pub(super) fn open_watches(&mut self) {
        let ids: Vec<u64> = self.board.watches.iter().map(|watch| watch.id).collect();
        let now = now_ms();
        for id in ids {
            self.watch_due_soon(id);
            let Some(kept) = self.watching.kept.0.get_mut(&id) else {
                continue;
            };
            let unfinished: Vec<u64> = kept
                .runs
                .iter()
                .filter(|run| run.state == RunState::AtWork)
                .map(|run| run.n)
                .collect();
            for n in unfinished {
                let note = "Stopped before it finished: Arbor was closed.".to_owned();
                kept.ended(n, note, None, now);
                self.watching.unsaved = true;
            }
        }
        // A session that no run of its watch remembers has nothing left to show it by.
        let nothing = Kept::default();
        let kept = &self.watching.kept.0;
        let unremembered: Vec<u64> = self
            .board
            .cards
            .iter()
            .filter(|card| {
                card.watch
                    .is_some_and(|id| !kept.get(&id).unwrap_or(&nothing).keeps(card.id))
            })
            .map(|card| card.id)
            .collect();
        for card in unremembered {
            self.remove_card(card);
        }
        self.start_waiting_runs_everywhere();
    }

    // ------------------------------------------------------------------ reading the source

    /// A source in words, as the person and an agent are told where an item came from.
    pub(super) fn source_in_words(&self, source: &Source) -> String {
        match source {
            Source::Tool { server, tool, .. } => match self.board.server(*server) {
                Some(server) => format!("the tool `{tool}` of the tool server \"{}\"", server.name),
                None => format!("the tool `{tool}` of a tool server that is no longer there"),
            },
            Source::Address { url, .. } => format!("the web address {url}"),
            Source::Command { command, .. } => format!("the command `{command}`"),
        }
    }

    /// Everything it takes to read `source`, with `values` as what it is sent along.
    pub(super) fn resolved(
        &self,
        source: &Source,
        values: Option<&Values>,
    ) -> Result<Resolved, Failure> {
        let refused = |why: String| Failure {
            kind: TroubleKind::Refused,
            why,
            wait_secs: None,
        };
        match source {
            Source::Tool {
                server,
                tool,
                arguments,
            } => {
                let Some(server) = self.board.server(*server) else {
                    return Err(refused("Its tool server is no longer there.".to_owned()));
                };
                if !server.enabled {
                    return Err(refused(format!(
                        "The tool server `{}` is switched off.",
                        server.name
                    )));
                }
                let reached = self.tool_of(server).map_err(|why| Failure {
                    // Most of what stands in the way here is a sign-in or a key.
                    kind: TroubleKind::SignIn,
                    why: format!("The tool server `{}` cannot be used. {why}", server.name),
                    wait_secs: None,
                })?;
                Ok(Resolved::Tool {
                    server: reached,
                    tool: tool.clone(),
                    arguments: arguments.clone(),
                })
            }
            plain => resolved_plain(plain, values),
        }
    }

    /// Check every watch that is due.
    pub(super) fn check_due_watches(&mut self) {
        let now = now_ms();
        let mut due: Vec<u64> = self
            .watching
            .due
            .iter()
            .filter(|(id, at)| **at <= now && !self.watching.reading.contains_key(id))
            .map(|(id, _)| *id)
            .collect();
        due.sort_unstable();
        for id in due {
            self.check_watch(id, false);
        }
        // A run that waited for its session to close from the last time.
        self.start_waiting_runs_everywhere();
        // What only another quiet check changed is written down now and then, not each time.
        if self.watching.unsaved && now.saturating_sub(self.watching.saved_ms) >= SAVED_EVERY_MS {
            self.save_watches();
        }
    }

    /// Write down what the watches remember.
    pub(super) fn save_watches(&mut self) {
        if !std::mem::take(&mut self.watching.unsaved) {
            return;
        }
        self.watching.saved_ms = now_ms();
        if let Err(error) = self.watching.kept.save(&self.watching.path) {
            let text = format!(
                "What your watches remember could not be saved to {}: {error}",
                self.watching.path.display()
            );
            self.notify(NoticeLevel::Error, &text);
        }
    }

    /// Read a watch's source now, on a task of its own. With one read of it under way
    /// already, that one is the check. A watch that is switched off reads nothing, whoever
    /// asks. `by_hand` when the person asked for it now: then triage is asked too, even if
    /// it failed a moment ago.
    pub(super) fn check_watch(&mut self, id: u64, by_hand: bool) {
        let Some(watch) = self.board.watch(id).filter(|watch| watch.enabled).cloned() else {
            return;
        };
        if by_hand {
            self.watching.by_hand.insert(id);
        }
        if self.watching.reading.contains_key(&id) {
            return;
        }
        self.watching.serial += 1;
        let serial = self.watching.serial;
        // Until it has answered it is not due again.
        self.watching.due.remove(&id);
        let resolved = self.resolved(&watch.source, self.secrets.of(id));
        let (resolved, http) = match (resolved, self.http.clone()) {
            (Err(failure), _) => return self.watch_read(id, serial, Err(failure), true),
            (Ok(_), None) => {
                let failure = Failure {
                    kind: TroubleKind::Unreachable,
                    why: "This copy of Arbor cannot reach anything over the network.".to_owned(),
                    wait_secs: None,
                };
                return self.watch_read(id, serial, Err(failure), true);
            }
            (Ok(resolved), Some(http)) => (resolved, http),
        };
        self.watching.reading.insert(id, serial);
        self.watching.dirty = true;
        let cwd = PathBuf::from(&watch.start.cwd);
        let messages = self.messages.clone();
        let reading =
            tokio::spawn(async move { read::read(&http, &resolved, &watch.reading, &cwd).await });
        tokio::spawn(async move {
            // Whatever becomes of the read, the watch hears of it, and checks again.
            let outcome = reading.await.unwrap_or_else(|_| {
                Err(Failure {
                    kind: TroubleKind::Unreachable,
                    why: "The read stopped before it had an answer.".to_owned(),
                    wait_secs: None,
                })
            });
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::WatchRead {
                    watch: id,
                    serial,
                    outcome,
                });
            }
        });
    }

    /// A watch's source has been read, or could not be. `unasked` for a failure found before
    /// anything was asked, which no read was started for.
    pub(super) fn watch_read(
        &mut self,
        id: u64,
        serial: u64,
        outcome: Result<Read, Failure>,
        unasked: bool,
    ) {
        if !unasked && self.watching.reading.get(&id) != Some(&serial) {
            // Of a watch that has since been changed or taken away.
            return;
        }
        self.watching.reading.remove(&id);
        let by_hand = self.watching.by_hand.remove(&id);
        // One switched off while it was being read makes nothing of what came back.
        let Some(watch) = self.board.watch(id).filter(|watch| watch.enabled).cloned() else {
            return;
        };
        let now = now_ms();
        let every = watch
            .every_secs
            .clamp(LEAST_EVERY_SECS, MOST_EVERY_SECS)
            .saturating_mul(1000);
        let picked = outcome.and_then(|read| {
            watch.reading.pick(read.fetched).map_err(|why| Failure {
                kind: TroubleKind::NoFit,
                why,
                wait_secs: None,
            })
        });
        let kept = self.watching.kept.of(id);
        // One thing where there was a list, or the other way about, is the source answering
        // with something else than it is read for: an error put as a page, say.
        let picked = picked.and_then(|picked| match kept.memory.shape_changed(&picked) {
            true => Err(Failure {
                kind: TroubleKind::NoFit,
                why: match picked.list {
                    true => "It returned a list where it returned one thing before.",
                    false => "It returned one thing where it returned a list before.",
                }
                .to_owned(),
                wait_secs: None,
            }),
            false => Ok(picked),
        });
        let picked = match picked {
            Ok(picked) => picked,
            Err(failure) => {
                // The source could not be asked: nothing is known of its items, and nothing
                // is made of that. It is tried again, less and less often.
                kept.fails += 1;
                let since_ms = match &kept.trouble {
                    Some(trouble) if trouble.kind == failure.kind => trouble.since_ms,
                    _ => now,
                };
                let wait = wait_after(&failure, kept.fails, every);
                let same = kept
                    .trouble
                    .as_ref()
                    .is_some_and(|trouble| trouble.why == failure.why);
                kept.trouble = Some(Trouble {
                    kind: failure.kind,
                    why: failure.why,
                    since_ms,
                });
                self.watching.due.insert(id, now.saturating_add(wait));
                match same {
                    true => self.watching.dirty = true,
                    false => self.watching.changed(),
                }
                return;
            }
        };
        let gap = kept.last_ok_ms.map(|last| now.saturating_sub(last));
        let long_closed = gap.is_some_and(|gap| gap > A_DAY_MS);
        let recovered = kept.trouble.take().is_some() || kept.fails > 0;
        kept.fails = 0;
        kept.last_ok_ms = Some(now);
        kept.by_text = picked.by_text();
        let events = kept.memory.take(&picked, now);
        self.watching.due.insert(id, now.saturating_add(every));
        self.watching.unsaved = true;
        self.watching.dirty = true;
        if recovered || !events.is_empty() {
            self.watching.changed();
        }

        // What happened to an item that has a run goes to that run. The rest is for triage.
        let mut to_runs: Vec<(u64, Event)> = Vec::new();
        for event in events {
            if !watch.counts.has(event.what) {
                continue;
            }
            // Where going does not count, an entry of a list that went and is back just as
            // it was never left: a search that shows it at one check and not at the next
            // would otherwise have its run continued every time, to say it is the same.
            if event.returned && !watch.counts.go {
                continue;
            }
            let kept = self.watching.kept.of(id);
            // After Arbor was closed for long, what is old starts nothing: with no time of
            // its own to go by, an item may be as old as Arbor was closed.
            let old = long_closed
                && event
                    .at_ms
                    .is_none_or(|at| now.saturating_sub(at) > A_DAY_MS);
            if old {
                kept.missed += 1;
                let why = "It is from while Arbor was closed, more than a day ago.";
                kept.log(&event, Verdict::Missed, why, None);
                continue;
            }
            let run = kept.run_of(&event.id).filter(|run| match run.state {
                RunState::Waiting | RunState::AtWork => true,
                RunState::Ended => {
                    run.card.is_some()
                        && now.saturating_sub(run.ended_ms.unwrap_or(run.began_ms)) <= A_DAY_MS
                }
            });
            match run.map(|run| run.n) {
                Some(n) => to_runs.push((n, event)),
                None => kept.hold(event),
            }
        }
        for (n, event) in to_runs {
            let text = triage::more(&watch, &event, None);
            let how = self.tell_run(id, n, text);
            self.watching
                .kept
                .of(id)
                .log(&event, Verdict::Join, how, Some(n));
        }
        self.sort_watch(id, by_hand);
    }

    // ------------------------------------------------------------------ triage

    /// `model` as something that can be asked one thing later, with nothing to act with.
    /// `Err` when it cannot be asked at all.
    pub(super) fn asker(&self, model: &Model) -> Result<Asker, String> {
        let named = model.model.as_deref().map(str::trim).unwrap_or_default();
        if model.provider == crate::local::PROVIDER {
            let on: Vec<_> = self
                .board
                .local
                .iter()
                .filter(|local| local.enabled && !self.board.local_off)
                .collect();
            let chosen = on
                .iter()
                .find(|local| {
                    local.name.eq_ignore_ascii_case(named)
                        || local.model.eq_ignore_ascii_case(named)
                })
                .or_else(|| on.first().filter(|_| named.is_empty() && on.len() == 1));
            let Some(chosen) = chosen else {
                return Err(format!(
                    "the local model \"{named}\" is not set up, or is switched off"
                ));
            };
            let Some(http) = self.local.http.clone() else {
                return Err("this copy of Arbor cannot reach model servers".to_owned());
            };
            return Ok(Asker::Local {
                http,
                at: self.local_endpoint(chosen),
                effort: chosen.effort.clone(),
            });
        }
        let Some(provider) = self.cli(&model.provider) else {
            return Err(format!(
                "the provider \"{}\" is not available",
                model.provider
            ));
        };
        // It is started with none of its CLI's tools where the CLI can be, which Claude Code
        // can. Either way it can change nothing, is given no tool servers, and starts where
        // there is nothing to read; whatever it asks leave for is refused. Its conversation
        // is not kept.
        let mut spec = AgentSpec::new(nowhere());
        spec.model = Some(named.to_owned()).filter(|model| !model.is_empty());
        spec.permission_mode = PermissionMode::Plan;
        spec.ephemeral = true;
        spec.no_tools = true;
        Ok(Asker::Cli { provider, spec })
    }

    /// Put what a watch holds to its triage model, in one turn, unless one is under way, the
    /// watch is switched off, or the model failed a moment ago and it is too soon to ask it
    /// again. With `now`, asked however lately it failed.
    fn sort_watch(&mut self, id: u64, now: bool) {
        if self.watching.sorting.contains_key(&id) {
            return;
        }
        let Some(watch) = self.board.watch(id).filter(|watch| watch.enabled).cloned() else {
            return;
        };
        let kept = self.watching.kept.of(id);
        if kept.held.is_empty() || (!now && now_ms() < kept.triage_after_ms) {
            return;
        }
        let asked: Vec<&Held> = kept.held.iter().take(triage::MOST_AT_ONCE).collect();
        let lines: Vec<u64> = asked.iter().map(|held| held.log).collect();
        let events: Vec<&Event> = asked.iter().map(|held| &held.event).collect();
        let prompt = triage::prompt(&watch, &events, &kept.runs, now_ms());
        self.watching.serial += 1;
        let serial = self.watching.serial;
        let asker = match self.asker(&watch.triage) {
            Ok(asker) => asker,
            Err(why) => return self.watch_sorted(id, serial, lines, Err(why), true),
        };
        self.watching.sorting.insert(id, serial);
        self.watching.dirty = true;
        let messages = self.messages.clone();
        let asking = tokio::spawn(asker.ask(prompt, TRIAGE_DEADLINE));
        tokio::spawn(async move {
            // Whatever becomes of the turn, the watch hears of it.
            let said = asking
                .await
                .unwrap_or_else(|_| Err("it stopped before it had answered".to_owned()));
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::WatchSorted {
                    watch: id,
                    serial,
                    lines,
                    said,
                });
            }
        });
    }

    /// The triage model answered about the items whose lines of the log are `lines`, or could
    /// not be asked. `unasked` for a model that could not be asked at all.
    pub(super) fn watch_sorted(
        &mut self,
        id: u64,
        serial: u64,
        lines: Vec<u64>,
        said: Result<Said, String>,
        unasked: bool,
    ) {
        if !unasked && self.watching.sorting.get(&id) != Some(&serial) {
            return;
        }
        self.watching.sorting.remove(&id);
        let Some(watch) = self.board.watch(id).cloned() else {
            return;
        };
        let kept = self.watching.kept.of(id);
        if let Ok(said) = &said {
            kept.spent.turns += 1;
            kept.spent.tokens_in += said.tokens_in;
            kept.spent.tokens_out += said.tokens_out;
        }
        if !watch.enabled {
            // Switched off while its model was thinking: the items wait until it is on again.
            return self.watching.changed();
        }
        // The items that were asked about and are still held, in the order they were asked.
        let asked: Vec<Held> = lines
            .iter()
            .filter_map(|line| kept.held.iter().find(|held| held.log == *line).cloned())
            .collect();
        let answers = said
            .map_err(|why| format!("The triage model could not be asked: {why}."))
            .and_then(|said| {
                triage::read(&said.text, lines.len())
                    .map_err(|why| format!("The triage model answered, but {why}."))
            });
        let answers = match answers {
            Ok(answers) => answers,
            Err(why) => {
                // Nothing is dropped: the items wait, and are asked about again at the next
                // check.
                kept.triage_fails += 1;
                kept.triage_trouble = Some(why);
                // A model that keeps failing is asked less and less often of its own accord.
                let every = watch
                    .every_secs
                    .clamp(LEAST_EVERY_SECS, MOST_EVERY_SECS)
                    .saturating_mul(1000);
                let wait = every
                    .saturating_mul(1 << kept.triage_fails.min(6))
                    .min(SLOWEST_MS);
                kept.triage_after_ms = now_ms().saturating_add(wait);
                return self.watching.changed();
            }
        };
        kept.triage_trouble = None;
        kept.triage_fails = 0;
        kept.triage_after_ms = 0;
        // Each line by its place in what was asked, which is how the answers name the items.
        let answer_for = |at: usize| answers.iter().find(|answer| answer.item == at + 1);
        let line_at = |at: usize| lines.get(at).copied();
        let mut starts: Vec<(Held, String, Option<String>)> = Vec::new();
        // The folder an answer names, when it is another than the usual one.
        let folder_of = |answer: &Answer| {
            answer
                .folder
                .filter(|n| *n > 1)
                .and_then(|n| watch.start.folder(n))
                .map(str::to_owned)
        };
        let mut joins: Vec<(Held, &Answer)> = Vec::new();
        for held in &asked {
            let Some(at) = lines.iter().position(|line| *line == held.log) else {
                continue;
            };
            let kept = self.watching.kept.of(id);
            let Some(answer) = answer_for(at) else {
                // It said nothing of this one. It is asked again, a few times.
                let waiting = kept.held.iter_mut().find(|waiting| waiting.log == held.log);
                let Some(waiting) = waiting else { continue };
                waiting.tries += 1;
                if waiting.tries >= MOST_TRIES {
                    let why = "The triage model said nothing of it, each time it was asked.";
                    kept.settle(held.log, Verdict::Note, why, None);
                    kept.held.retain(|waiting| waiting.log != held.log);
                }
                continue;
            };
            kept.held.retain(|waiting| waiting.log != held.log);
            match answer.verdict {
                Verdict::Start => {
                    starts.push((held.clone(), answer.why.clone(), folder_of(answer)));
                }
                Verdict::Join => joins.push((held.clone(), answer)),
                verdict => kept.settle(held.log, verdict, &answer.why, None),
            }
        }
        // Items that are one piece of work start one run: each start, with what joins it.
        let from = self.source_in_words(&watch.source);
        let now = now_ms();
        let mut started: HashMap<u64, u64> = HashMap::new();
        for (held, why, folder) in &starts {
            let with: Vec<&(Held, &Answer)> = joins
                .iter()
                .filter(|(_, answer)| {
                    answer.same_as.and_then(|other| line_at(other - 1)) == Some(held.log)
                })
                .collect();
            let mut about: Vec<(&Event, &str)> = vec![(&held.event, why.as_str())];
            about.extend(
                with.iter()
                    .map(|(joined, answer)| (&joined.event, answer.why.as_str())),
            );
            let task = triage::task(&watch, &from, &about);
            let items = about.iter().map(|(event, _)| event.id.clone()).collect();
            let kept = self.watching.kept.of(id);
            let run = kept.new_run(&held.event.title, items, task, now);
            if let Some(started) = kept.run_mut(run) {
                started.cwd = folder.clone();
            }
            kept.settle(held.log, Verdict::Start, why, Some(run));
            for (joined, answer) in with {
                kept.settle(joined.log, Verdict::Join, &answer.why, Some(run));
            }
            started.insert(held.log, run);
        }
        // What joins a run already known is told to it, or starts work of its own if that
        // run is no longer there to be told.
        for (held, answer) in joins {
            if answer
                .same_as
                .and_then(|other| line_at(other - 1))
                .is_some_and(|line| started.contains_key(&line))
            {
                continue;
            }
            let kept = self.watching.kept.of(id);
            let known = answer.run.filter(|n| {
                kept.run(*n).is_some_and(|run| {
                    run.state != RunState::Ended
                        || (run.card.is_some()
                            && now.saturating_sub(run.ended_ms.unwrap_or(run.began_ms)) <= A_DAY_MS)
                })
            });
            match known {
                Some(n) => {
                    kept.join(n, &held.event.id);
                    kept.settle(held.log, Verdict::Join, &answer.why, Some(n));
                    let text = triage::more(&watch, &held.event, Some(&answer.why));
                    self.tell_run(id, n, text);
                }
                None => {
                    let task = triage::task(&watch, &from, &[(&held.event, answer.why.as_str())]);
                    let items = vec![held.event.id.clone()];
                    let run = kept.new_run(&held.event.title, items, task, now);
                    if let Some(started) = kept.run_mut(run) {
                        started.cwd = folder_of(answer);
                    }
                    kept.settle(held.log, Verdict::Start, &answer.why, Some(run));
                }
            }
        }
        self.watching.changed();
        self.start_waiting_runs(id);
        // More than one turn's worth was waiting.
        self.sort_watch(id, true);
    }

    // ------------------------------------------------------------------ runs

    /// Tell run `n` of a watch `text`. One at work hears it when its agent next pauses; one
    /// that ended is continued with it; one waiting to start is given it when it does. Says
    /// which, as the log has it.
    fn tell_run(&mut self, id: u64, n: u64, text: String) -> &'static str {
        let kept = self.watching.kept.of(id);
        let Some(run) = kept.run_mut(n) else {
            return "Its run is no longer remembered.";
        };
        run.queued.push(text);
        let how = match run.state {
            RunState::Waiting => "Its run is waiting to start, and is told then.",
            RunState::AtWork => "Told to its run, which is at work.",
            RunState::Ended => {
                // Continued where it left off, when there is room.
                run.state = RunState::Waiting;
                run.ended_ms = None;
                run.note = "Waiting to be continued.".to_owned();
                "Its run had ended, and is continued."
            }
        };
        self.watching.changed();
        self.start_waiting_runs(id);
        how
    }

    fn start_waiting_runs_everywhere(&mut self) {
        let ids: Vec<u64> = self.board.watches.iter().map(|watch| watch.id).collect();
        for id in ids {
            self.start_waiting_runs(id);
        }
    }

    /// Start the runs of a watch that wait, the oldest first, while fewer than may be at work
    /// at once are. One whose session is still closing from the last time waits a moment
    /// longer, and does not hold up the others.
    fn start_waiting_runs(&mut self, id: u64) {
        // One that is switched off, or held for the person to look at, starts nothing.
        if !self.board.watch(id).is_some_and(|watch| watch.enabled) {
            return;
        }
        let waiting = |run: &&Run| run.state == RunState::Waiting;
        let kept = self.watching.kept.of(id);
        let waiting: Vec<u64> = kept.runs.iter().filter(waiting).map(|run| run.n).collect();
        for n in waiting {
            if self.watching.kept.of(id).at_work() >= RUNS_AT_ONCE {
                return;
            }
            match self.start_watch_run(id, n) {
                Ok(true) => self.watching.changed(),
                Ok(false) => {}
                Err(why) => {
                    let now = now_ms();
                    let kept = self.watching.kept.of(id);
                    if let Some(run) = kept.run_mut(n) {
                        run.queued.clear();
                    }
                    kept.ended(n, format!("Not started: {why}"), None, now);
                    let name = self.board.watch(id).map(|watch| watch.name.clone());
                    let text = format!(
                        "The watch \"{}\" could not start work. {why}",
                        name.unwrap_or_default()
                    );
                    self.notify(NoticeLevel::Warn, &text);
                    self.watching.changed();
                }
            }
        }
    }

    /// The team a watch starts, and how long its run is given.
    fn watch_team(&self, watch: &Watch) -> Result<(String, TeamDesign, u64), String> {
        let ready = || {
            self.providers
                .iter()
                .find(|known| known.status == ProviderStatus::Ready)
                .or(self.providers.first())
                .map(|known| known.id.clone())
                .unwrap_or_default()
        };
        let chosen = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
        match &watch.start.runs {
            Runs::Agent { agent } => {
                let Some(agent) = self.board.agent(*agent).cloned() else {
                    return Err("Its agent is no longer in the library.".to_owned());
                };
                // One set to run on whatever its feature runs on has no feature here.
                let on = agent.provider.clone().unwrap_or_else(ready);
                if self.provider(&on).is_none() {
                    return Err(format!(
                        "\"{on}\", which {} runs on, is not available.",
                        agent.name
                    ));
                }
                let team = TeamDesign {
                    provider: on,
                    architect_model: chosen(&agent.model),
                    architect_effort: chosen(&agent.effort),
                    architect_instructions: chosen(&Some(agent.instructions.trim().to_owned())),
                    ..TeamDesign::default()
                };
                Ok((agent.name, team, outside::DEADLINE_SECS))
            }
            Runs::Workflow { workflow } => {
                let Some(workflow) = self.board.workflow(*workflow).cloned() else {
                    return Err("Its workflow is no longer there.".to_owned());
                };
                let named = workflow.team.provider.clone();
                let on = match self.provider(&named) {
                    Some(_) => named.clone(),
                    None if named == crate::local::PROVIDER => named.clone(),
                    None => ready(),
                };
                if self.provider(&on).is_none() {
                    return Err(format!(
                        "\"{named}\", which the workflow {} runs on, is not available.",
                        workflow.name
                    ));
                }
                let same_kind = self.same_kind(&named, &on);
                let onto = TeamDesign {
                    provider: on,
                    ..TeamDesign::default()
                };
                let team = workflow.team_for(&onto, same_kind);
                Ok((workflow.name, team, TEAM_DEADLINE_SECS))
            }
            Runs::Architect {
                provider,
                model,
                effort,
            } => {
                // Left to whatever starts over soonest, it is chosen now, on that one's usual
                // model. With nothing known to have room it is tried on what is ready.
                let soonest = watch.start.runs.soonest();
                let provider = match soonest {
                    true => {
                        (self.by_soonest_reset(now_ms()).into_iter().next()).unwrap_or_else(ready)
                    }
                    false => provider.clone(),
                };
                if self.provider(&provider).is_none() {
                    return Err(format!("\"{provider}\" is not available."));
                }
                let team = TeamDesign {
                    provider,
                    architect_model: chosen(model).filter(|_| !soonest),
                    architect_effort: chosen(effort).filter(|_| !soonest),
                    ..TeamDesign::default()
                };
                Ok((watch.name.clone(), team, TEAM_DEADLINE_SECS))
            }
        }
    }

    /// Start run `n` of a watch on what it is waiting to be told: as a new card, or for one
    /// that ended, by continuing the session it had. `Ok(false)` when that session is still
    /// closing from the last time, and the run has to wait a moment longer.
    fn start_watch_run(&mut self, id: u64, n: u64) -> Result<bool, String> {
        let Some(watch) = self.board.watch(id).cloned() else {
            return Err("Its watch is no longer there.".to_owned());
        };
        let kept = self.watching.kept.of(id);
        let Some(run) = kept.run(n).cloned() else {
            return Err("It is no longer remembered.".to_owned());
        };
        let told = run.queued.join("\n\n");
        let cwd = run.cwd.clone().unwrap_or_else(|| watch.start.cwd.clone());
        if !Path::new(&cwd).is_dir() {
            return Err(format!("The folder {cwd} does not exist."));
        }
        let (name, team, deadline_secs) = self.watch_team(&watch)?;
        let continued = run.card.filter(|card| self.board.card(*card).is_some());
        let live = |card: &u64| self.runs.get(card).is_some_and(|t| t.run.is_live());
        if continued.as_ref().is_some_and(live) {
            return Ok(false);
        }
        let card = match continued {
            Some(card) => {
                // What it may do is the watch's to say, as it stands now.
                if let Some(saved) = self.board.card_mut(card) {
                    saved.permission_mode = watch.start.permission_mode;
                }
                self.launch(card, true)?;
                let sent = self.runs.get_mut(&card).is_some_and(|tracked| {
                    tracked.dirty = true;
                    tracked.run.send_watched(&told)
                });
                if !sent {
                    self.stop_card(card);
                    return Err("Its session could not be reopened.".to_owned());
                }
                card
            }
            None => {
                let card = self.board.add(CardDraft {
                    images: Vec::new(),
                    title: format!("{name}: {}", run.title),
                    description: told,
                    cwd,
                    team,
                    permission_mode: watch.start.permission_mode,
                    ticket: None,
                });
                if let Some(saved) = self.board.card_mut(card) {
                    saved.watch = Some(id);
                    // It works in the folder the person chose, beside whatever else is there.
                    saved.own_copy = false;
                }
                self.board_dirty = true;
                let live = match self.launch(card, false) {
                    Ok(()) => self.runs.get(&card).is_some_and(|t| t.run.is_live()),
                    Err(why) => {
                        self.remove_card(card);
                        return Err(why);
                    }
                };
                if !live {
                    let why = self.last_said(card);
                    self.remove_card(card);
                    return Err(format!("{name} could not be started. {why}")
                        .trim()
                        .to_owned());
                }
                card
            }
        };
        let now = now_ms();
        let kept = self.watching.kept.of(id);
        if let Some(run) = kept.run_mut(n) {
            run.card = Some(card);
            run.state = RunState::AtWork;
            run.queued.clear();
            run.note = "At work.".to_owned();
            if continued.is_none() {
                run.began_ms = now;
            }
        }
        self.watching.jobs.insert(
            card,
            WatchJob {
                watch: id,
                run: n,
                since_ms: now,
                steps: Vec::new(),
                report: String::new(),
                stopped: false,
            },
        );
        // However long it goes on, it is stopped when its time is up.
        let messages = self.messages.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(deadline_secs)).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::WatchRunOverdue {
                    card,
                    since_ms: now,
                });
            }
        });
        Ok(true)
    }

    /// Note what the agent of a watch's run did, as the session of `card` reports it. Returns
    /// the permission request to refuse, since nobody is there to be asked it.
    pub(super) fn watch_saw(&mut self, card: u64, event: &AgentEvent) -> Option<String> {
        let job = self.watching.jobs.get_mut(&card)?;
        let (step, refused) = match event {
            AgentEvent::Text {
                kind: TextKind::Assistant,
                text,
                parent: None,
                ..
            } => {
                job.report.clone_from(text);
                return None;
            }
            AgentEvent::PermissionRequest(request) => (
                format!("{REFUSED}: {}", request.summary.trim()),
                Some(request.id.clone()),
            ),
            AgentEvent::ToolCall {
                name,
                summary,
                parent: None,
                ..
            } => (used(name, summary), None),
            _ => return None,
        };
        kept_step(&mut job.steps, &step);
        refused
    }

    /// The session of `card` has had something happen that may end its watch's run: `turn` is
    /// how a turn that just finished went, `handed_over` that its agent is done and nothing is
    /// left going, `exited` that its agent is gone.
    pub(super) fn watch_turn_over(
        &mut self,
        card: u64,
        turn: Option<TurnOutcome>,
        handed_over: bool,
        exited: bool,
    ) {
        let Some(job) = self.watching.jobs.get(&card) else {
            return;
        };
        let (id, n) = (job.watch, job.run);
        let live = self.runs.get(&card).is_some_and(|t| t.run.is_live());
        let outcome = match turn {
            // Gone to be started again as the team it laid out is not gone.
            _ if exited && live => return,
            _ if exited => Err("its agent stopped before it finished".to_owned()),
            Some(TurnOutcome::Interrupted) => Err("it was stopped".to_owned()),
            Some(TurnOutcome::Failed(why)) => Err(why),
            _ if handed_over => Ok(()),
            _ => return,
        };
        // What happened to its items while it was at work is what it does next.
        let kept = self.watching.kept.of(id);
        let told = kept.run(n).map(|run| run.queued.join("\n\n"));
        let told = told.unwrap_or_default();
        if outcome.is_ok() && !told.is_empty() {
            let sent = self.runs.get_mut(&card).is_some_and(|tracked| {
                tracked.dirty = true;
                tracked.run.send_watched(&told)
            });
            if sent {
                if let Some(run) = self.watching.kept.of(id).run_mut(n) {
                    run.queued.clear();
                }
                return;
            }
        }
        self.watch_run_over(card, outcome);
    }

    /// The time a watch's run is given is up. If it is still the same run at work, it is
    /// stopped there.
    pub(super) fn watch_run_overdue(&mut self, card: u64, since_ms: u64) {
        let same = |job: &WatchJob| job.since_ms == since_ms;
        if self.watching.jobs.get(&card).is_some_and(same) {
            let late = "it did not finish in the time it is given".to_owned();
            self.watch_run_over(card, Err(late));
        }
    }

    /// The run of a watch that is had as `card` is over: keep how it went, stop what is left
    /// of it, and start the next that waits.
    fn watch_run_over(&mut self, card: u64, outcome: Result<(), String>) {
        let Some(job) = self.watching.jobs.remove(&card) else {
            return;
        };
        // Its conversation stays, to be read or continued; whoever continues it by hand is
        // asked as anybody is.
        if let Some(generation) = self.runs.get(&card).map(|tracked| tracked.generation) {
            self.forget_callers(card, generation);
        }
        self.stop_card(card);
        let refused = job
            .steps
            .iter()
            .filter(|step| step.starts_with(REFUSED))
            .count();
        let note = match &outcome {
            Ok(()) if refused == 1 => "Finished, with one thing refused.".to_owned(),
            Ok(()) if refused > 1 => format!("Finished, with {refused} things refused."),
            Ok(()) => "Finished.".to_owned(),
            Err(_) if job.stopped => "Stopped before it finished.".to_owned(),
            Err(why) => format!("Did not finish: {}.", why.trim().trim_end_matches('.')),
        };
        if outcome.is_err() && !job.stopped {
            let name = self.board.watch(job.watch).map(|watch| watch.name.clone());
            let text = format!(
                "A run of the watch \"{}\": {note}",
                name.unwrap_or_default()
            );
            self.notify(NoticeLevel::Warn, &text);
        }
        let live: Vec<u64> = self
            .runs
            .iter()
            .filter(|(_, tracked)| tracked.run.is_live())
            .map(|(card, _)| *card)
            .collect();
        let kept = self.watching.kept.of(job.watch);
        kept.ended(job.run, note, Some(job.report), now_ms());
        if let Some(run) = kept.run_mut(job.run) {
            match job.stopped {
                // The person stopped it: what it was still to be told goes with it.
                true => run.queued.clear(),
                // What it was not told before it ended, it is continued with.
                false if !run.queued.is_empty() => {
                    run.state = RunState::Waiting;
                    run.ended_ms = None;
                    run.note = "Waiting to be continued.".to_owned();
                }
                false => {}
            }
        }
        // Its own card is closing, not at work; one the person went on with is.
        let gone = kept.forget_old_runs(|other| other != card && live.contains(&other));
        for card in gone {
            self.remove_card(card);
        }
        self.watching.changed();
        self.start_waiting_runs(job.watch);
    }

    /// The card a run of a watch was had as is going: the run is over if it was at work, and
    /// its watch no longer has the card to show for it.
    pub(super) fn watch_card_going(&mut self, card: u64) {
        if let Some(job) = self.watching.jobs.get_mut(&card) {
            job.stopped = true;
            self.watch_run_over(card, Err("it was stopped".to_owned()));
        }
        for kept in self.watching.kept.0.values_mut() {
            for run in kept.runs.iter_mut().filter(|run| run.card == Some(card)) {
                run.card = None;
                self.watching.unsaved = true;
                self.watching.dirty = true;
            }
        }
    }

    /// Stop a run of a watch, as the person asked. One that waits is taken off the list.
    pub(super) fn stop_watch_run(&mut self, id: u64, n: u64) {
        let kept = self.watching.kept.of(id);
        let Some(run) = kept.run(n).cloned() else {
            return;
        };
        match (run.state, run.card) {
            (RunState::AtWork, Some(card)) => {
                if let Some(job) = self.watching.jobs.get_mut(&card) {
                    job.stopped = true;
                }
                self.watch_run_over(card, Err("it was stopped".to_owned()));
            }
            (RunState::Waiting, _) => {
                if let Some(run) = kept.run_mut(n) {
                    run.queued.clear();
                }
                kept.ended(n, "Taken off before it started.".to_owned(), None, now_ms());
                self.watching.changed();
            }
            _ => {}
        }
    }

    /// The application is closing: the runs at work go with it, and each says so.
    pub(super) fn stop_watch_runs(&mut self) {
        let jobs: Vec<(u64, WatchJob)> = self.watching.jobs.drain().collect();
        let now = now_ms();
        for (card, job) in jobs {
            if let Some(generation) = self.runs.get(&card).map(|tracked| tracked.generation) {
                self.forget_callers(card, generation);
            }
            self.stop_card(card);
            let note = "Stopped before it finished: Arbor was closed.".to_owned();
            self.watching
                .kept
                .of(job.watch)
                .ended(job.run, note, Some(job.report), now);
        }
        self.watching.unsaved = true;
        self.save_watches();
    }

    // ------------------------------------------------------------------ the log

    /// The person says the verdict in line `line` of a watch's log was wrong and should have
    /// been `should`: kept with the watch as an example for triage. With `None` they take
    /// that back.
    pub(super) fn mark_watch_verdict(&mut self, id: u64, line: u64, should: Option<Verdict>) {
        let kept = self.watching.kept.of(id);
        let Some(logged) = kept.log.iter_mut().find(|logged| logged.n == line) else {
            return;
        };
        if should.is_some_and(|should| !should.given() || should == logged.verdict) {
            return;
        }
        let was = logged.should;
        logged.should = should;
        let logged = logged.clone();
        if let Some(watch) = self.board.watch_mut(id) {
            // What they said of this line before no longer stands.
            if let Some(was) = was {
                let same = |example: &crate::watch::Example| {
                    example.text == logged.text && example.should == was
                };
                if let Some(at) = watch.examples.iter().rposition(same) {
                    watch.examples.remove(at);
                }
            }
            if let Some(should) = should {
                watch.learn(&logged, should);
            }
            self.board_dirty = true;
        }
        self.watching.changed();
    }

    // ------------------------------------------------------------------ setting one up

    /// Read `source` once as `reading` says, on a task of its own, and tell the interface
    /// what items it found. With `work_out`, that model is first asked to work the reading
    /// out from those words and what the source returned, and the source is read by what it
    /// proposes. `watch` is the watch being changed, whose kept values stand in for those the
    /// draft leaves out.
    pub(super) fn try_watch(
        &mut self,
        request: u64,
        source: SourceDraft,
        reading: Reading,
        watch: Option<u64>,
        cwd: &str,
        work_out: Option<(String, Model)>,
    ) {
        let failed = |problem: String| Change::WatchTried {
            request,
            tried: WatchTry {
                problem: Some(problem),
                ..WatchTry::default()
            },
        };
        if let Some(problem) = source.problem().or_else(|| reading.problem()) {
            return self.outbox.push(failed(problem));
        }
        // Only a watch's own: ids are shared with tool servers, whose keys are not for this.
        let kept = watch
            .filter(|id| self.board.watch(*id).is_some())
            .and_then(|id| self.secrets.of(id));
        let (source, values) = source.settle(kept);
        let from = self.source_in_words(&source);
        let resolved = self.resolved(&source, Some(&values));
        let (resolved, http) = match (resolved, self.http.clone()) {
            (Err(failure), _) => return self.outbox.push(failed(failure.why)),
            (Ok(_), None) => {
                let why = "This copy of Arbor cannot reach anything over the network.";
                return self.outbox.push(failed(why.to_owned()));
            }
            (Ok(resolved), Some(http)) => (resolved, http),
        };
        let work_out = match work_out {
            Some((words, model)) => match self.asker(&model) {
                Ok(asker) => Some((words, asker)),
                Err(why) => {
                    let why = format!("The model cannot be asked to work it out: {why}.");
                    return self.outbox.push(failed(why));
                }
            },
            None => None,
        };
        let cwd = match cwd.trim() {
            "" => PathBuf::from(&self.config.default_cwd),
            cwd => PathBuf::from(cwd),
        };
        let cwd = Some(cwd)
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let tried = tried(&http, &resolved, reading, &cwd, &from, work_out).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::WatchTried { request, tried });
            }
        });
    }

    /// Tell the interface which tools of the tool server `server` a watch may read with:
    /// those the server marks as only reading.
    pub(super) fn list_watch_tools(&mut self, request: u64, server: u64) {
        let failed = |problem: String| Change::WatchTools {
            request,
            server,
            tools: Vec::new(),
            problem: Some(problem),
        };
        let Some(saved) = self.board.server(server) else {
            return self
                .outbox
                .push(failed("That tool server is no longer there.".to_owned()));
        };
        let reached = match (self.tool_of(saved), self.http.clone()) {
            (Err(why), _) => return self.outbox.push(failed(why)),
            (Ok(_), None) => {
                let why = "This copy of Arbor cannot reach anything over the network.";
                return self.outbox.push(failed(why.to_owned()));
            }
            (Ok(reached), Some(http)) => (reached, http),
        };
        let cwd = Some(PathBuf::from(&self.config.default_cwd))
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let messages = self.messages.clone();
        tokio::spawn(async move {
            let (reached, http) = reached;
            let tools = read::tools(&http, &reached, &cwd).await.map(|listed| {
                let text = |tool: &Value, name: &str| {
                    tool[name].as_str().unwrap_or_default().trim().to_owned()
                };
                listed
                    .iter()
                    .map(|tool| WatchTool {
                        name: text(tool, "name"),
                        description: text(tool, "description"),
                        schema: tool["inputSchema"].clone(),
                    })
                    .collect()
            });
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::WatchTools {
                    request,
                    server,
                    tools,
                });
            }
        });
    }

    // ------------------------------------------------------------------ what is shown

    pub(super) fn watch_views(&self) -> Vec<WatchView> {
        let nothing = Kept::default();
        self.board
            .watches
            .iter()
            .map(|watch| {
                let kept = self.watching.kept.0.get(&watch.id).unwrap_or(&nothing);
                let shown = kept.log.len().saturating_sub(LOG_SHOWN);
                WatchView {
                    from: self.source_in_words(&watch.source),
                    next_check_ms: self.watching.due.get(&watch.id).copied(),
                    checking: self.watching.reading.contains_key(&watch.id),
                    sorting: self.watching.sorting.contains_key(&watch.id),
                    settled: kept.memory.settled,
                    last_ok_ms: kept.last_ok_ms,
                    trouble: kept.trouble.clone(),
                    triage_trouble: kept.triage_trouble.clone(),
                    waiting: kept.held.len(),
                    here: kept.memory.here(),
                    by_text: kept.by_text,
                    missed: kept.missed,
                    spent: kept.spent,
                    // What a run is still to be told is its own business.
                    runs: kept
                        .runs
                        .iter()
                        .map(|run| Run {
                            queued: Vec::new(),
                            ..run.clone()
                        })
                        .collect(),
                    log: kept.log[shown..].to_vec(),
                    watch: watch.clone(),
                }
            })
            .collect()
    }

    /// Who is making or changing a watch with the application's tools, and what they may
    /// themselves do without asking.
    pub(super) fn watch_maker(&self, caller: Caller) -> (String, PermissionMode) {
        (self.who_is(caller), self.leave_of(caller))
    }
}

/// Everything it takes to read a source that is a web address or a command, with `values`
/// as what it is sent along.
pub(super) fn resolved_plain(
    source: &Source,
    values: Option<&Values>,
) -> Result<Resolved, Failure> {
    let refused = |why: String| Failure {
        kind: TroubleKind::Refused,
        why,
        wait_secs: None,
    };
    let valued = |names: &[String], what: &str| -> Result<Vec<(String, String)>, Failure> {
        names
            .iter()
            .map(|name| {
                values
                    .and_then(|values| values.get(name))
                    .map(|value| (name.clone(), value.clone()))
                    .ok_or_else(|| {
                        refused(format!(
                            "The value of its {what} {name} is no longer on this computer. \
                             Open the watch and enter it again."
                        ))
                    })
            })
            .collect()
    };
    match source {
        Source::Tool { .. } => Err(refused("Its tool server is not known here.".to_owned())),
        Source::Address { url, headers } => Ok(Resolved::Address {
            url: url.clone(),
            headers: valued(headers, "header")?,
        }),
        Source::Command { command, env } => {
            let home = home();
            let mut words = words(command)
                .map_err(refused)?
                .into_iter()
                .map(|word| at_home(word, home.as_deref()));
            let Some(program) = words.next() else {
                return Err(refused("It has no command to run.".to_owned()));
            };
            Ok(Resolved::Command {
                program,
                args: words.collect(),
                env: valued(env, "variable")?,
            })
        }
    }
}

/// How long a watch waits before it tries a source again that failed `fails` times in a row:
/// what the source asked for where it said, and otherwise longer each time, up to a limit.
/// A watch never stops trying.
fn wait_after(failure: &Failure, fails: u32, every: u64) -> u64 {
    let slowest = match failure.kind {
        TroubleKind::TooOften => SLOWEST_REFUSED_MS,
        _ => SLOWEST_MS,
    };
    let doubled = every.saturating_mul(1 << fails.saturating_sub(1).min(8));
    let asked = failure.wait_secs.map(|secs| secs.saturating_mul(1000));
    // One that refused for being asked too often is left alone for a while even on the
    // first refusal.
    let least = match failure.kind {
        TroubleKind::TooOften => every.saturating_mul(4),
        _ => every,
    };
    asked
        .unwrap_or(doubled)
        .clamp(least.min(slowest), slowest.max(every))
}

/// Read a source once and say what items are found, for the person to see. With `work_out`,
/// what the source returns is first shown to a model with the person's words, and the source
/// is then read as the model proposes.
pub(super) async fn tried(
    http: &reqwest::Client,
    source: &Resolved,
    mut reading: Reading,
    cwd: &Path,
    from: &str,
    work_out: Option<(String, Asker)>,
) -> WatchTry {
    /// The most of what a source returned that an interface is sent, in characters, and the
    /// most items.
    const MOST_SHOWN: usize = 6_000;
    const ITEMS_SHOWN: usize = 50;
    let mut tried = WatchTry::default();
    if let Some((words, asker)) = work_out {
        // However the source answered is worth showing the model, a failure included.
        let any_answer = Reading {
            when: vec![Test {
                path: STATUS.to_owned(),
                is: Is::Absent,
                value: Value::Null,
            }],
            ..Reading::default()
        };
        let first = match read::read(http, source, &any_answer, cwd).await {
            Ok(first) => first,
            Err(failure) => {
                tried.problem = Some(failure.why);
                return tried;
            }
        };
        tried.sample = shortened(&first.sample, MOST_SHOWN);
        let from = match (source, first.fetched.status) {
            (Resolved::Address { .. }, Some(status)) => {
                format!("{from}, which answered with the status {status} just now")
            }
            (Resolved::Command { .. }, Some(status)) => {
                format!("{from}, which exited with {status} just now")
            }
            _ => from.to_owned(),
        };
        let prompt = setup::prompt(&words, &from, first.schema.as_ref(), &first.sample);
        let proposed = asker
            .ask(prompt, SETUP_DEADLINE)
            .await
            .and_then(|said| setup::read(&said.text));
        match proposed {
            Ok(proposed) => {
                reading = proposed.reading.clone();
                tried.proposed = Some(proposed);
            }
            Err(why) => {
                tried.problem = Some(format!("The model could not work the reading out: {why}."));
                return tried;
            }
        }
    }
    let read = match read::read(http, source, &reading, cwd).await {
        Ok(read) => read,
        Err(failure) => {
            tried.problem = Some(failure.why);
            return tried;
        }
    };
    tried.sample = shortened(&read.sample, MOST_SHOWN);
    match reading.pick(read.fetched) {
        Ok(picked) => {
            tried.entries = picked.entries;
            tried.list = picked.list;
            tried.cut = picked.cut;
            tried.by_text = picked.by_text();
            tried.items = picked.items.into_iter().take(ITEMS_SHOWN).collect();
        }
        Err(why) => tried.problem = Some(why),
    }
    tried
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_that_fails_is_tried_again_less_and_less_often_and_never_given_up() {
        let failure = |kind, wait_secs| Failure {
            kind,
            why: String::new(),
            wait_secs,
        };
        let down = failure(TroubleKind::Unreachable, None);
        let waits: Vec<u64> = (1..=12)
            .map(|fails| wait_after(&down, fails, 60_000))
            .collect();
        assert_eq!(&waits[..5], [60_000, 120_000, 240_000, 480_000, SLOWEST_MS]);
        assert!(waits.iter().all(|wait| *wait <= SLOWEST_MS));
        // A source that says how long to leave it alone is left alone that long.
        let refused = failure(TroubleKind::TooOften, Some(600));
        assert_eq!(wait_after(&refused, 1, 60_000), 600_000);
        // One that does not say is left alone a while from the first refusal.
        let refused = failure(TroubleKind::TooOften, None);
        assert_eq!(wait_after(&refused, 1, 60_000), 240_000);
        assert_eq!(wait_after(&refused, 9, 60_000), SLOWEST_REFUSED_MS);
        // A long wait asked for is not waited out for ever.
        let refused = failure(TroubleKind::TooOften, Some(86_400));
        assert_eq!(wait_after(&refused, 1, 60_000), SLOWEST_REFUSED_MS);
    }
}
