//! The Kanban board: features to build, each with the team that will build it.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::agent::{AgentSpec, PermissionMode, Role, Stage};
use crate::goal::Goal;
use crate::images::{self, Image};
use crate::library::{self, LibraryAgent};
use crate::local::LocalModel;
use crate::own_copy::OwnCopy;
use crate::schedule::{AgentJob, Schedule, ScheduleDraft};
use crate::servers::Server;
use crate::shipped::Shipped;
use crate::watch::{Runs, Watch};
use crate::workflow::Workflow;

/// Who set something up with the application's tools, as it is known from one run to the
/// next: a feature, or a schedule or a watch, whose every run has a card of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Maker {
    Feature(u64),
    Schedule(u64),
    Watch(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    /// Described, not started.
    Backlog,
    /// Agents are working on it, or it is waiting on the person mid-work.
    InProgress,
    /// The agents think they are done and the person has not looked yet.
    Review,
    Done,
}

/// Who works on a feature: an architect, and the workers it may delegate to. With no workers
/// the architect decides for itself what help to bring in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamDesign {
    /// Which CLI runs this team, by its provider's name. The workers are that CLI's own
    /// sub-agents, so the whole team shares it.
    #[serde(default = "first_provider")]
    pub provider: String,
    /// Model for the architect. `None` leaves the choice to the provider's CLI.
    #[serde(default)]
    pub architect_model: Option<String>,
    /// How hard the architect should think. `None` leaves it to the provider's CLI.
    #[serde(default)]
    pub architect_effort: Option<String>,
    /// Whether the architect runs in its CLI's fast mode. Off unless chosen: it costs more.
    #[serde(default)]
    pub architect_fast: bool,
    /// Standing instructions for the architect, beyond the feature itself.
    #[serde(default)]
    pub architect_instructions: Option<String>,
    #[serde(default)]
    pub workers: Vec<Role>,
    /// The order the workers are used in, and where the work goes back to when a stage finds
    /// problems. Empty leaves the order to the architect.
    #[serde(default)]
    pub stages: Vec<Stage>,
    /// The agents from the library this team uses, by their ids: see [`crate::library`]. What
    /// each is and runs on is read from the library when the team is started.
    #[serde(default)]
    pub library: Vec<u64>,
    /// The workflow this team was laid out by, by its id, if it was: see [`crate::workflow`].
    /// The team is the feature's own from then on, so this says where it came from and no
    /// more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<u64>,
    /// Whether the architect is to choose a workflow for the feature when it is first
    /// started, before any work begins. It is asked once: what it chooses becomes this team.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub choose_workflow: bool,
    /// Where the person put what is not a stage in the picture of the team, as (x, y) by what
    /// it is: "architect", and "loose" for the workers in no stage. A stage keeps its own
    /// place. It says nothing about the work.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, [i32; 2]>,
}

/// The provider of boards saved before there was a choice.
fn first_provider() -> String {
    "claude".to_owned()
}

impl Default for TeamDesign {
    fn default() -> Self {
        Self {
            provider: first_provider(),
            architect_model: None,
            architect_effort: None,
            architect_fast: false,
            architect_instructions: None,
            workers: Vec::new(),
            stages: Vec::new(),
            library: Vec::new(),
            workflow: None,
            choose_workflow: false,
            places: BTreeMap::new(),
        }
    }
}

impl TeamDesign {
    /// Whether `worker` runs on another provider than the team's own, and so outside the
    /// architect's CLI. A local model that leads a team has no CLI: all its workers are.
    pub fn outside(&self, worker: &Role) -> bool {
        self.provider == crate::local::PROVIDER
            || worker
                .runs_on
                .as_deref()
                .map(str::trim)
                .is_some_and(|on| !on.is_empty() && on != self.provider)
    }

    /// Why this team cannot be started as it is, if it cannot. `library` is what there is for
    /// it to use agents from.
    pub fn problem(&self, library: &[LibraryAgent]) -> Option<String> {
        let mut names = std::collections::HashSet::new();
        for worker in &self.workers {
            let name = &worker.name;
            let valid = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
            if !valid {
                return Some(format!(
                    "The worker name {name:?} may only use letters, digits, '-' and '_'."
                ));
            }
            if !names.insert(name) {
                return Some(format!("Two workers are named {name:?}."));
            }
            if worker.description.trim().is_empty() {
                return Some(format!(
                    "The worker {name:?} needs a description: the architect decides by it when to delegate."
                ));
            }
        }
        if let Some(problem) = library::problem(self, library) {
            return Some(problem);
        }
        // A stage may name a library agent as it would a worker.
        let mut everyone = self.workers.clone();
        everyone.extend(
            library::used(self, library)
                .into_iter()
                .map(LibraryAgent::role),
        );
        crate::plan::problem(&self.stages, &everyone)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: u64,
    pub title: String,
    /// The feature, in the person's words. This is what the architect is asked to build.
    pub description: String,
    /// The images and other files that go with the description, handed to the architect along
    /// with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
    pub column: Column,
    /// Directory the agents work in.
    pub cwd: String,
    #[serde(default)]
    pub team: TeamDesign,
    /// What the agents may do without asking.
    #[serde(default)]
    pub permission_mode: PermissionMode,
    /// The provider's id for this card's conversation, once it has one. It lets the
    /// conversation be continued after the app restarts, and be asked questions.
    #[serde(default)]
    pub session: Option<String>,
    /// The provider this card's conversation was had on, when the card has since been pointed
    /// at another and has had no conversation there yet. What was said cannot go from one CLI
    /// to another, so the next architect is told it instead: see [`Card::run_on`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<Moved>,
    /// Where the work stands, in the architect's own words, as it last noted it.
    #[serde(default)]
    pub progress: Option<ProgressNote>,
    /// The notes before the current one, oldest first: how the work stood at each earlier point.
    /// Cards saved before these were kept start with none.
    #[serde(default)]
    pub earlier_notes: Vec<ProgressNote>,
    /// The commits and pull requests its agents shipped, oldest first. They stay when the
    /// feature is started again: the work they point at is still there.
    #[serde(default)]
    pub shipped: Vec<Shipped>,
    /// When the card was made and each time it changed column since, oldest first. Cards made
    /// before this was kept start with an empty history.
    #[serde(default)]
    pub moves: Vec<Move>,
    /// The commit its folder was at when its agents were last started on its brief, where the
    /// folder is in a git repository. Everything the feature changed is counted from here.
    #[serde(default)]
    pub started_from: Option<String>,
    /// The ticket this feature is for in a tracker outside Arbor, such as Linear: its web
    /// address, or failing that its id there. It is what ties the two together when an agent
    /// brings tickets in or reports back on them.
    #[serde(default)]
    pub ticket: Option<String>,
    /// What its agents work until it is met, if the person set that: see [`crate::goal`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<Goal>,
    /// What its architect had found out when it laid the rest of the work out for itself,
    /// which the workers of that team are told from their start. `None` for a team the
    /// person set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
    /// Whether its agents are to work in a copy of the project of their own, rather than in
    /// its folder beside whatever else is at work there. So for every feature made since
    /// features were all given one; not for one made before that, which goes on working where
    /// its conversation was had.
    #[serde(default)]
    pub own_copy: bool,
    /// That copy, once it has been made: from the feature's first start until it is taken away.
    #[serde(default)]
    pub copy: Option<OwnCopy>,
    /// The schedule this card is a run of, for one made to run a schedule's agent: that agent
    /// is its lead, its description the task. Such a card is no feature on the person's board,
    /// and goes with the schedule's memory of that run. `None` for every feature.
    #[serde(default)]
    pub schedule: Option<u64>,
    /// The watch this card is a run of, for one made when a watch found something that needs
    /// work: see [`crate::watch`]. Like a schedule's run it is no feature on the person's
    /// board, and goes with the watch's memory of that run. `None` for every feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<u64>,
    /// Whether this is a chat: a conversation with a model about whatever the person likes,
    /// with no feature to build. Such a card is not on the board, has no team and no copy of
    /// the project, and its description is the first thing the person said.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chat: bool,
    /// Whether this is a task run with nobody there: see [`crate::unattended`]. Its agents
    /// work in its folder itself and never in a copy of the project, since whoever handed the
    /// task over looks for the work there, and its description is the whole of the task.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_place: bool,
    /// Whether its one agent is left as its CLI has it: none of Arbor's tools, nothing said on
    /// top of the CLI's own system prompt, no helpers. For measuring what Arbor adds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bare: bool,
    /// Set once the feature has been put away: done long enough ago that it is off the board
    /// and its conversation is kept as its story only. Everything else about it stays as it
    /// was, and is what it is remembered by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<Archived>,
}

/// What is noted of a feature when it is put away, on top of what the card already says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Archived {
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The last thing its architect said: as a rule, its account of what was done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// The changes its agents made to files, a line each, in the order they were made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
}

/// How long a feature stays on the board once it is done, unless the person says otherwise.
pub const ARCHIVE_AFTER_DAYS: u32 = 7;

/// Where a card's conversation was had, for a card since pointed at another provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    /// The provider it was had on, by its name.
    pub provider: String,
    /// That provider's id for it, if it had got one, which only that provider can pick up
    /// again.
    #[serde(default)]
    pub session: Option<String>,
}

/// A card arriving in a column: made (in the backlog), or moved there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub column: Column,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The architect's own short account of where a feature's work stands. It is a conversation
/// boiled down to what matters for going on with it: what is done, and what is left. It
/// outlives the application being closed, and the conversation itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressNote {
    pub done: String,
    pub left: String,
    /// When it was noted, in milliseconds since the Unix epoch.
    pub at_ms: u64,
}

impl ProgressNote {
    /// The note as it is handed back to an agent.
    pub fn told(&self) -> String {
        format!("Done: {}\nLeft: {}", self.done.trim(), self.left.trim())
    }
}

/// How many earlier notes a card keeps; past that the oldest are dropped.
const EARLIER_NOTES_KEPT: usize = 200;

impl Card {
    /// When it last arrived in the column it is in, where that was noted.
    pub fn here_since(&self) -> Option<u64> {
        self.moves
            .last()
            .filter(|last| last.column == self.column)
            .map(|last| last.at_ms)
    }

    /// When it was done, as nearly as can be told: when it arrived in the done column, or for
    /// a card from before arrivals were noted, when its agents last noted or shipped anything.
    pub fn done_at(&self) -> Option<u64> {
        self.here_since().or_else(|| {
            let noted = self.notes().map(|note| note.at_ms);
            let shipped = self.shipped.iter().map(|shipped| shipped.at_ms);
            noted.chain(shipped).max()
        })
    }

    /// Whether it is a feature that is done and still on the board: what can be put away.
    pub fn can_be_archived(&self) -> bool {
        self.column == Column::Done && self.is_feature() && self.archived.is_none()
    }

    /// Every note its architect made of where the work stood, oldest first.
    pub fn notes(&self) -> impl Iterator<Item = &ProgressNote> {
        self.earlier_notes.iter().chain(&self.progress)
    }

    /// Note where the work stands now. The note before it joins the earlier ones.
    pub fn note(&mut self, done: &str, left: &str) {
        let new = ProgressNote {
            done: done.to_owned(),
            left: left.to_owned(),
            at_ms: now_ms(),
        };
        if let Some(previous) = self.progress.take() {
            // An agent repeating itself must not fill the history with copies.
            if previous.done != new.done || previous.left != new.left {
                self.keep_earlier(previous);
            }
        }
        self.progress = Some(new);
    }

    /// Begin again with no current note. The one there was joins the earlier ones: it is of
    /// no use to the new attempt, but the person can still read it. Says whether there was one.
    pub fn shelve_note(&mut self) -> bool {
        let Some(previous) = self.progress.take() else {
            return false;
        };
        self.keep_earlier(previous);
        true
    }

    /// Add to the earlier notes, dropping the oldest past the most kept.
    fn keep_earlier(&mut self, note: ProgressNote) {
        self.earlier_notes.push(note);
        let extra = self.earlier_notes.len().saturating_sub(EARLIER_NOTES_KEPT);
        self.earlier_notes.drain(..extra);
    }

    /// Point this card at another provider. A conversation belongs to the CLI that had it and
    /// another cannot continue it, so the one it has is set aside, with where it was had: the
    /// next architect is given what was said in place of the conversation itself. Pointed back
    /// before anything was said elsewhere, it has its conversation again.
    pub fn run_on(&mut self, provider: &str) {
        if self.team.provider == provider {
            return;
        }
        let from = std::mem::replace(&mut self.team.provider, provider.to_owned());
        match (self.session.take(), self.moved_from.take()) {
            (Some(session), _) => {
                self.moved_from = Some(Moved {
                    provider: from,
                    session: Some(session),
                });
            }
            (None, Some(moved)) if moved.provider == provider => {
                self.session = moved.session;
            }
            (None, moved) => self.moved_from = moved,
        }
    }

    /// Whether there is a conversation to go on with: one its provider can pick up, or one had
    /// on another provider, which its next architect is told of.
    pub fn has_conversation(&self) -> bool {
        self.session.is_some() || self.moved_from.is_some()
    }

    /// How to start this card's architect.
    pub fn spec(&self) -> AgentSpec {
        AgentSpec {
            model: self
                .team
                .architect_model
                .clone()
                .filter(|m| !m.trim().is_empty()),
            effort: self
                .team
                .architect_effort
                .clone()
                .filter(|e| !e.trim().is_empty()),
            fast: self.team.architect_fast,
            permission_mode: self.permission_mode,
            instructions: self
                .team
                .architect_instructions
                .clone()
                .filter(|text| !text.trim().is_empty()),
            team: self
                .team
                .workers
                .iter()
                .filter(|worker| !self.team.outside(worker))
                .cloned()
                .collect(),
            outside: self
                .team
                .workers
                .iter()
                .filter(|worker| self.team.outside(worker))
                .cloned()
                .collect(),
            stages: self.team.stages.clone(),
            ..AgentSpec::new(self.place())
        }
    }

    /// Where its agents work: its own copy of the project if it has one, and its folder
    /// otherwise.
    pub fn place(&self) -> &str {
        match &self.copy {
            Some(copy) => &copy.place,
            None => &self.cwd,
        }
    }

    /// Whether this is a feature of the person's board, rather than a run of a schedule or
    /// of a watch, or a chat.
    pub fn is_feature(&self) -> bool {
        self.schedule.is_none() && self.watch.is_none() && !self.chat
    }

    /// The first message to the architect. For a schedule's run and a task run with nobody
    /// there that is the task alone, and for a chat what the person said first.
    pub fn brief(&self) -> String {
        if !self.is_feature() || self.in_place {
            return self.description.trim().to_owned();
        }
        format!("{}\n\n{}", self.title.trim(), self.description.trim())
            .trim()
            .to_owned()
    }
}

/// What a new or edited card is made of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardDraft {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// The images and other files that go with the description: see [`Card::images`].
    #[serde(default)]
    pub images: Vec<Image>,
    pub cwd: String,
    #[serde(default)]
    pub team: TeamDesign,
    #[serde(default)]
    pub permission_mode: PermissionMode,
    /// The ticket it is for in a tracker outside Arbor, if any: see [`Card::ticket`].
    #[serde(default)]
    pub ticket: Option<String>,
}

/// A ticket as it is kept: without the space around it, and not at all when nothing is left.
fn tidy_ticket(ticket: Option<String>) -> Option<String> {
    ticket
        .map(|ticket| ticket.trim().to_owned())
        .filter(|ticket| !ticket.is_empty())
}

/// A second (or third) account of a CLI: the same CLI, signed in as someone else, keeping its
/// sign-in in a folder of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// What cards call it, e.g. "claude-2".
    pub id: String,
    /// The CLI it is an account of, by the name of that CLI's usual provider, e.g. "claude".
    pub kind: String,
    pub label: String,
}

/// How a program other than the application's own agents reaches its tools: where, and with
/// what key. Both stay the same from one run of the application to the next, so that a program
/// set up once goes on working.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnServer {
    /// Whether anything outside is let in at all.
    pub enabled: bool,
    /// The port on this machine it listens on.
    pub port: u16,
    /// What a caller must present.
    pub token: String,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// Every card. Cards of one column appear in this order.
    pub cards: Vec<Card>,
    /// What is done on a timer: questions put to cards' sessions, and agents run on tasks of
    /// their own.
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    /// What is read every so often for news that needs work: see [`crate::watch`]. What each
    /// remembers is kept apart, and so is whatever its source is sent along.
    #[serde(default)]
    pub watches: Vec<Watch>,
    /// Accounts added beyond each CLI's usual one.
    #[serde(default)]
    pub accounts: Vec<Account>,
    /// What every session's architect is told from its start, in the person's own words.
    /// `None` leaves it as the application wrote it; empty tells it nothing.
    #[serde(default)]
    pub session_prompt: Option<String>,
    /// Tool servers the person set up for every agent to use. Their secrets are kept apart:
    /// see [`crate::servers`].
    #[serde(default)]
    pub servers: Vec<Server>,
    /// The agents the person designed to use in any feature: see [`crate::library`].
    #[serde(default)]
    pub agents: Vec<LibraryAgent>,
    /// The application's own tools as programs other than its agents reach them, once the
    /// person has let any in.
    #[serde(default)]
    pub own_server: Option<OwnServer>,
    /// Models on the person's own computer, set up to be given a feature's small tasks. The
    /// key of one whose server wants a key is kept apart, with the tool servers' secrets.
    #[serde(default)]
    pub local: Vec<LocalModel>,
    /// The person switched every local model off for now: none is given work until they
    /// switch them back on. Each stays set up as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_off: bool,
    /// The ways of laying work out the person set up to follow in any feature: see
    /// [`crate::workflow`].
    #[serde(default)]
    pub workflows: Vec<Workflow>,
    /// How many days a feature stays on the board once it is done, before it is put away by
    /// itself, where the person has said: 0 for never. See [`Board::archive_after_days`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_after: Option<u32>,
    /// The person lets agents work in their own browser, where an agent's CLI has a way to:
    /// see [`crate::AgentSpec::browser`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub browser: bool,
    /// The person lets agents see the screen and work the mouse and keyboard: the `computer`
    /// tool, where this build of Arbor has it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub computer: bool,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    next_schedule_id: u64,
    #[serde(default)]
    next_server_id: u64,
    #[serde(default)]
    next_agent_id: u64,
    #[serde(default)]
    next_workflow_id: u64,
}

impl Board {
    /// How many days a feature stays on the board once it is done, before it is put away by
    /// itself. `None` leaves every one where it is until the person puts it away.
    pub fn archive_after_days(&self) -> Option<u32> {
        match self.archive_after {
            None => Some(ARCHIVE_AFTER_DAYS),
            Some(0) => None,
            days => days,
        }
    }

    /// The features that have been done for longer than they stay on the board, as of `now_ms`.
    pub fn due_for_archive(&self, now_ms: u64) -> Vec<u64> {
        let Some(days) = self.archive_after_days() else {
            return Vec::new();
        };
        let kept_for = u64::from(days) * 24 * 60 * 60 * 1000;
        self.cards
            .iter()
            .filter(|card| card.can_be_archived())
            // One with nothing to tell its age by is from before any of that was kept: long
            // enough ago.
            .filter(|card| now_ms.saturating_sub(card.done_at().unwrap_or(0)) >= kept_for)
            .map(|card| card.id)
            .collect()
    }

    /// Read a board from `path`. A missing file is an empty board.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Write the board to `path`, replacing the file in one step so that a crash mid-write
    /// cannot leave half a board behind. Only this user can read it: the address of a tool
    /// server can have a key in it.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        crate::servers::write_private(
            path,
            &serde_json::to_vec_pretty(self).map_err(io::Error::other)?,
        )
    }

    pub fn card(&self, id: u64) -> Option<&Card> {
        self.cards.iter().find(|card| card.id == id)
    }

    pub fn card_mut(&mut self, id: u64) -> Option<&mut Card> {
        self.cards.iter_mut().find(|card| card.id == id)
    }

    /// Add a card at the bottom of the backlog and return its id.
    pub fn add(&mut self, draft: CardDraft) -> u64 {
        self.next_id = self
            .next_id
            .max(self.cards.iter().map(|c| c.id).max().unwrap_or(0))
            + 1;
        let id = self.next_id;
        self.cards.push(Card {
            id,
            title: draft.title,
            description: draft.description,
            images: images::checked(draft.images),
            column: Column::Backlog,
            cwd: draft.cwd,
            team: draft.team,
            permission_mode: draft.permission_mode,
            session: None,
            moved_from: None,
            progress: None,
            earlier_notes: Vec::new(),
            shipped: Vec::new(),
            moves: vec![Move {
                column: Column::Backlog,
                at_ms: now_ms(),
            }],
            started_from: None,
            ticket: tidy_ticket(draft.ticket),
            goal: None,
            found: None,
            own_copy: true,
            copy: None,
            schedule: None,
            watch: None,
            chat: false,
            in_place: false,
            bare: false,
            archived: None,
        });
        id
    }

    /// Add a chat that opens with `draft`'s description, and return its id. It is a card like
    /// any other to the agents' machinery, and kept off the board.
    pub fn add_chat(&mut self, draft: CardDraft) -> u64 {
        let id = self.add(draft);
        if let Some(card) = self.card_mut(id) {
            card.chat = true;
            card.own_copy = false;
        }
        id
    }

    /// Change what a card says. Returns whether the card exists.
    pub fn edit(&mut self, id: u64, draft: CardDraft) -> bool {
        let Some(card) = self.card_mut(id) else {
            return false;
        };
        // A conversation belongs to the CLI that had it; another one is told what was said.
        card.run_on(&draft.team.provider);
        card.title = draft.title;
        card.description = draft.description;
        card.images = images::checked(draft.images);
        card.cwd = draft.cwd;
        card.team = draft.team;
        card.permission_mode = draft.permission_mode;
        card.ticket = tidy_ticket(draft.ticket);
        true
    }

    /// The card that is for `ticket`, if there is one.
    pub fn card_for_ticket(&self, ticket: &str) -> Option<&Card> {
        let ticket = ticket.trim();
        self.cards
            .iter()
            .find(|card| card.ticket.as_deref() == Some(ticket))
    }

    /// Move a card to `column`, as its `position`-th card (or last when `None` or too large).
    /// Returns whether the card exists.
    pub fn move_card(&mut self, id: u64, column: Column, position: Option<usize>) -> bool {
        // One that was put away is not on the board to be moved: it is brought back first.
        let Some(from) = self
            .cards
            .iter()
            .position(|card| card.id == id && card.archived.is_none())
        else {
            return false;
        };
        let mut card = self.cards.remove(from);
        if card.column != column {
            card.column = column;
            card.moves.push(Move {
                column,
                at_ms: now_ms(),
            });
        }
        // Where in the whole list the column's `position`-th card sits; past the column's end
        // means after everything, which keeps the card last in its column.
        let at = position
            .and_then(|position| {
                self.cards
                    .iter()
                    .enumerate()
                    .filter(|(_, other)| other.column == column)
                    .nth(position)
                    .map(|(at, _)| at)
            })
            .unwrap_or(self.cards.len());
        self.cards.insert(at, card);
        true
    }

    /// Remove a card, and with it the schedules that asked it things.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.cards.len();
        self.cards.retain(|card| card.id != id);
        self.schedules.retain(|schedule| schedule.card != Some(id));
        self.cards.len() != before
    }

    pub fn schedule_mut(&mut self, id: u64) -> Option<&mut Schedule> {
        self.schedules.iter_mut().find(|schedule| schedule.id == id)
    }

    /// Add a schedule, switched on, and return its id.
    pub fn add_schedule(&mut self, draft: ScheduleDraft) -> u64 {
        let highest = self.schedules.iter().map(|s| s.id).max().unwrap_or(0);
        self.next_schedule_id = self.next_schedule_id.max(highest) + 1;
        let id = self.next_schedule_id;
        self.schedules.push(Schedule {
            id,
            card: draft.card,
            question: draft.question,
            cron: draft.cron,
            enabled: true,
            job: draft.job,
            last_run: None,
            earlier_runs: Vec::new(),
            made_by: None,
            maker: None,
            trial: false,
        });
        id
    }

    pub fn remove_schedule(&mut self, id: u64) -> bool {
        let before = self.schedules.len();
        self.schedules.retain(|schedule| schedule.id != id);
        self.schedules.len() != before
    }

    pub fn server(&self, id: u64) -> Option<&Server> {
        self.servers.iter().find(|server| server.id == id)
    }

    pub fn server_mut(&mut self, id: u64) -> Option<&mut Server> {
        self.servers.iter_mut().find(|server| server.id == id)
    }

    /// An id for a tool server, a local model or a watch that is about to be added. Ids are
    /// never used twice, by any of them, so the secrets kept for one that was removed cannot
    /// become another's.
    pub fn new_server_id(&mut self) -> u64 {
        let servers = self.servers.iter().map(|s| s.id);
        let highest = servers
            .chain(self.local.iter().map(|m| m.id))
            .chain(self.watches.iter().map(|w| w.id))
            .max()
            .unwrap_or(0);
        self.next_server_id = self.next_server_id.max(highest) + 1;
        self.next_server_id
    }

    pub fn agent(&self, id: u64) -> Option<&LibraryAgent> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    /// An id for a library agent that is about to be added. Ids are never used twice, so a
    /// team that still lists one that was removed cannot come by another in its place.
    pub fn new_agent_id(&mut self) -> u64 {
        let highest = self.agents.iter().map(|agent| agent.id).max().unwrap_or(0);
        self.next_agent_id = self.next_agent_id.max(highest) + 1;
        self.next_agent_id
    }

    /// Put `agent` in the library, in place of the one with its id if there is one. The teams
    /// that use it, features' and workflows' alike, know it by its id, but their stages by its
    /// name: a new name is carried over to them.
    pub fn save_agent(&mut self, agent: LibraryAgent) {
        let Some(at) = self.agents.iter().position(|other| other.id == agent.id) else {
            return self.agents.push(agent);
        };
        let was = std::mem::replace(&mut self.agents[at], agent.clone());
        if was.name == agent.name {
            return;
        }
        let teams = self.cards.iter_mut().map(|card| &mut card.team);
        for team in teams.chain(self.workflows.iter_mut().map(|workflow| &mut workflow.team)) {
            if !team.library.contains(&agent.id) {
                continue;
            }
            for name in team.stages.iter_mut().flat_map(|stage| &mut stage.workers) {
                if *name == was.name {
                    name.clone_from(&agent.name);
                }
            }
        }
    }

    /// Take an agent out of the library, out of every team that used it, and with it the
    /// schedules that ran it. Returns whether there was such an agent.
    pub fn remove_agent(&mut self, id: u64) -> bool {
        let Some(at) = self.agents.iter().position(|agent| agent.id == id) else {
            return false;
        };
        let gone = self.agents.remove(at);
        self.schedules
            .retain(|schedule| schedule.job.as_ref().and_then(AgentJob::runs_agent) != Some(id));
        // And a watch that started it has nothing left to start.
        self.watches
            .retain(|watch| watch.start.runs != Runs::Agent { agent: id });
        for card in &mut self.cards {
            if !card.team.library.contains(&id) {
                continue;
            }
            card.team.library.retain(|used| *used != id);
            // Unless a worker of the team's own has taken the name since.
            if !card
                .team
                .workers
                .iter()
                .any(|worker| worker.name == gone.name)
            {
                for stage in &mut card.team.stages {
                    stage.workers.retain(|name| *name != gone.name);
                }
            }
        }
        // A workflow that used it goes on without it, as a feature's team does.
        for workflow in &mut self.workflows {
            let team = &mut workflow.team;
            if !team.library.contains(&id) {
                continue;
            }
            team.library.retain(|used| *used != id);
            if !team.workers.iter().any(|worker| worker.name == gone.name) {
                for stage in &mut team.stages {
                    stage.workers.retain(|name| *name != gone.name);
                }
            }
        }
        true
    }

    pub fn workflow(&self, id: u64) -> Option<&Workflow> {
        self.workflows.iter().find(|workflow| workflow.id == id)
    }

    /// An id for a workflow that is about to be added. Ids are never used twice, so a feature
    /// that says it came from one that was removed cannot seem to have come from another.
    pub fn new_workflow_id(&mut self) -> u64 {
        let highest = self.workflows.iter().map(|w| w.id).max().unwrap_or(0);
        self.next_workflow_id = self.next_workflow_id.max(highest) + 1;
        self.next_workflow_id
    }

    /// Keep `workflow`, in place of the one with its id if there is one.
    pub fn save_workflow(&mut self, workflow: Workflow) {
        match self
            .workflows
            .iter_mut()
            .find(|other| other.id == workflow.id)
        {
            Some(kept) => *kept = workflow,
            None => self.workflows.push(workflow),
        }
    }

    /// Forget a workflow. The features laid out by it keep their teams, which are their own,
    /// and no longer say where those came from. Returns whether there was such a workflow.
    pub fn remove_workflow(&mut self, id: u64) -> bool {
        let before = self.workflows.len();
        self.workflows.retain(|workflow| workflow.id != id);
        // A schedule that ran it has nothing left to run.
        self.schedules
            .retain(|schedule| schedule.job.as_ref().and_then(|job| job.workflow) != Some(id));
        self.watches
            .retain(|watch| watch.start.runs != Runs::Workflow { workflow: id });
        for card in &mut self.cards {
            if card.team.workflow == Some(id) {
                card.team.workflow = None;
            }
        }
        self.workflows.len() != before
    }

    /// The library agents a new feature is given without anybody asking, by id.
    pub fn agents_for_every_feature(&self) -> Vec<u64> {
        let given = self.agents.iter().filter(|agent| agent.every_feature);
        given.map(|agent| agent.id).collect()
    }

    pub fn local_model(&self, id: u64) -> Option<&LocalModel> {
        self.local.iter().find(|model| model.id == id)
    }

    pub fn local_model_mut(&mut self, id: u64) -> Option<&mut LocalModel> {
        self.local.iter_mut().find(|model| model.id == id)
    }

    /// The ids of everything a secret may be kept for: the tool servers, and the local models.
    pub fn kept_for(&self) -> Vec<u64> {
        let servers = self.servers.iter().map(|server| server.id);
        servers
            .chain(self.local.iter().map(|model| model.id))
            .chain(self.watches.iter().map(|watch| watch.id))
            .collect()
    }

    pub fn watch(&self, id: u64) -> Option<&Watch> {
        self.watches.iter().find(|watch| watch.id == id)
    }

    pub fn watch_mut(&mut self, id: u64) -> Option<&mut Watch> {
        self.watches.iter_mut().find(|watch| watch.id == id)
    }

    pub fn remove_watch(&mut self, id: u64) -> bool {
        let before = self.watches.len();
        self.watches.retain(|watch| watch.id != id);
        self.watches.len() != before
    }

    pub fn remove_server(&mut self, id: u64) -> bool {
        let before = self.servers.len();
        self.servers.retain(|server| server.id != id);
        self.servers.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(title: &str) -> CardDraft {
        CardDraft {
            images: Vec::new(),
            title: title.into(),
            description: String::new(),
            cwd: "/work".into(),
            team: TeamDesign::default(),
            permission_mode: PermissionMode::Default,
            ticket: None,
        }
    }

    fn titles(board: &Board, column: Column) -> Vec<&str> {
        board
            .cards
            .iter()
            .filter(|card| card.column == column)
            .map(|card| card.title.as_str())
            .collect()
    }

    #[test]
    fn new_cards_join_the_bottom_of_the_backlog() {
        let mut board = Board::default();
        let a = board.add(draft("a"));
        let b = board.add(draft("b"));
        assert_ne!(a, b);
        assert_eq!(titles(&board, Column::Backlog), ["a", "b"]);
    }

    #[test]
    fn a_card_remembers_when_it_changed_column() {
        let mut board = Board::default();
        let a = board.add(draft("a"));
        board.add(draft("b"));
        board.move_card(a, Column::InProgress, None);
        // Reordering within a column is not a move.
        board.move_card(a, Column::InProgress, Some(0));
        board.move_card(a, Column::Review, None);
        let card = board.card(a).unwrap();
        let columns: Vec<Column> = card.moves.iter().map(|m| m.column).collect();
        assert_eq!(
            columns,
            [Column::Backlog, Column::InProgress, Column::Review]
        );
        assert!(card.moves.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
        assert!(card.moves[0].at_ms > 0);
    }

    #[test]
    fn a_card_saved_before_moves_were_kept_loads_with_none() {
        let json = r#"{"id":1,"title":"t","description":"","column":"done","cwd":"/w"}"#;
        let card: Card = serde_json::from_str(json).unwrap();
        assert!(card.moves.is_empty());
    }

    #[test]
    fn a_card_keeps_the_notes_before_the_current_one() {
        let mut board = Board::default();
        let id = board.add(draft("a"));
        let card = board.card_mut(id).unwrap();
        card.note("one", "two");
        card.note("three", "four");
        card.note("five", "six");
        let text = |n: &ProgressNote| (n.done.clone(), n.left.clone());
        assert_eq!(
            text(card.progress.as_ref().unwrap()),
            ("five".into(), "six".into())
        );
        let earlier: Vec<_> = card.earlier_notes.iter().map(text).collect();
        assert_eq!(
            earlier,
            [
                ("one".into(), "two".into()),
                ("three".into(), "four".into())
            ]
        );
    }

    #[test]
    fn repeating_a_note_does_not_add_to_the_earlier_ones() {
        let mut board = Board::default();
        let id = board.add(draft("a"));
        let card = board.card_mut(id).unwrap();
        card.note("one", "two");
        card.note("one", "two");
        assert!(card.earlier_notes.is_empty());
        let current = card.progress.as_ref().unwrap();
        assert_eq!(
            (current.done.as_str(), current.left.as_str()),
            ("one", "two")
        );
    }

    #[test]
    fn shelving_the_note_keeps_it_among_the_earlier_ones() {
        let mut board = Board::default();
        let id = board.add(draft("a"));
        let card = board.card_mut(id).unwrap();
        assert!(!card.shelve_note());
        assert!(card.progress.is_none() && card.earlier_notes.is_empty());
        card.note("one", "two");
        assert!(card.shelve_note());
        assert!(card.progress.is_none());
        assert_eq!(card.earlier_notes.len(), 1);
        assert_eq!(card.earlier_notes[0].done, "one");
        assert!(!card.shelve_note());
        assert_eq!(card.earlier_notes.len(), 1);
        card.note("three", "four");
        assert_eq!(card.progress.as_ref().unwrap().done, "three");
        assert_eq!(card.earlier_notes.len(), 1);
        assert_eq!(card.earlier_notes[0].done, "one");
    }

    #[test]
    fn a_card_saved_before_earlier_notes_were_kept_loads_with_none() {
        let json = r#"{"id":1,"title":"t","description":"","column":"done","cwd":"/w"}"#;
        let card: Card = serde_json::from_str(json).unwrap();
        assert!(card.earlier_notes.is_empty());
    }

    #[test]
    fn only_the_most_recent_earlier_notes_are_kept() {
        let mut board = Board::default();
        let id = board.add(draft("a"));
        let card = board.card_mut(id).unwrap();
        let total = EARLIER_NOTES_KEPT + 5;
        for n in 0..=total {
            card.note(&format!("done {n}"), "left");
        }
        assert_eq!(card.earlier_notes.len(), EARLIER_NOTES_KEPT);
        assert_eq!(card.earlier_notes[0].done, "done 5");
        assert_eq!(
            card.earlier_notes.last().unwrap().done,
            format!("done {}", total - 1)
        );
        assert_eq!(
            card.progress.as_ref().unwrap().done,
            format!("done {total}")
        );
    }

    #[test]
    fn ids_are_never_reused() {
        let mut board = Board::default();
        let a = board.add(draft("a"));
        let b = board.add(draft("b"));
        assert!(board.remove(b));
        let c = board.add(draft("c"));
        assert!(c > b && b > a);
    }

    #[test]
    fn a_card_moves_to_a_position_within_its_new_column() {
        let mut board = Board::default();
        let ids: Vec<u64> = ["a", "b", "c", "d"]
            .into_iter()
            .map(|title| board.add(draft(title)))
            .collect();
        board.move_card(ids[0], Column::InProgress, None);
        board.move_card(ids[1], Column::InProgress, None);
        assert_eq!(titles(&board, Column::InProgress), ["a", "b"]);
        assert_eq!(titles(&board, Column::Backlog), ["c", "d"]);

        board.move_card(ids[3], Column::InProgress, Some(1));
        assert_eq!(titles(&board, Column::InProgress), ["a", "d", "b"]);

        // Reordering within a column, and a position past the end.
        board.move_card(ids[1], Column::InProgress, Some(0));
        assert_eq!(titles(&board, Column::InProgress), ["b", "a", "d"]);
        board.move_card(ids[1], Column::InProgress, Some(99));
        assert_eq!(titles(&board, Column::InProgress), ["a", "d", "b"]);

        assert!(!board.move_card(999, Column::Done, None));
    }

    #[test]
    fn a_board_survives_being_saved_and_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("board.json");
        assert_eq!(Board::load(&path).unwrap(), Board::default());

        let mut board = Board::default();
        let id = board.add(CardDraft {
            description: "Do the thing".into(),
            team: TeamDesign {
                architect_model: Some("opus".into()),
                workers: vec![Role {
                    name: "explorer".into(),
                    description: "Finds things.".into(),
                    instructions: "Read only.".into(),
                    model: Some("haiku".into()),
                    effort: None,
                    runs_on: None,
                }],
                ..TeamDesign::default()
            },
            ..draft("Feature")
        });
        board.move_card(id, Column::Review, None);
        board.save(&path).unwrap();
        assert_eq!(Board::load(&path).unwrap(), board);

        // Ids keep counting up after a reload.
        let mut reloaded = Board::load(&path).unwrap();
        assert!(reloaded.add(draft("next")) > id);
    }

    #[test]
    fn a_damaged_board_file_is_an_error_not_an_empty_board() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(
            Board::load(&path).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn deleting_a_card_takes_its_schedules_with_it() {
        let mut board = Board::default();
        let keep = board.add(draft("keep"));
        let gone = board.add(draft("gone"));
        let schedule = |card| ScheduleDraft {
            card: Some(card),
            question: "Status?".into(),
            cron: "0 9 * * *".into(),
            job: None,
        };
        let first = board.add_schedule(schedule(keep));
        let second = board.add_schedule(schedule(gone));
        assert_ne!(first, second);

        board.remove(gone);
        assert_eq!(board.schedules.len(), 1);
        assert_eq!(board.schedules[0].card, Some(keep));
        // Ids are not reused, so nothing can mistake a new schedule for a deleted one.
        assert!(board.add_schedule(schedule(keep)) > second);
    }

    #[test]
    fn a_team_that_cannot_work_says_why() {
        let worker = |name: &str, description: &str| Role {
            name: name.into(),
            description: description.into(),
            instructions: String::new(),
            model: None,
            effort: None,
            runs_on: None,
        };
        let team = |workers: Vec<Role>| TeamDesign {
            workers,
            ..TeamDesign::default()
        };
        assert_eq!(team(vec![]).problem(&[]), None);
        assert_eq!(
            team(vec![worker("explorer", "Finds things.")]).problem(&[]),
            None
        );
        let problem = |workers| team(workers).problem(&[]).unwrap();
        assert!(problem(vec![worker("code reviewer", "x")]).contains("may only use"));
        assert!(problem(vec![worker("", "x")]).contains("may only use"));
        assert!(problem(vec![worker("a", "x"), worker("a", "y")]).contains("Two workers"));
        assert!(problem(vec![worker("a", "  ")]).contains("needs a description"));
    }

    #[test]
    fn a_card_briefs_its_architect_about_the_team() {
        let mut board = Board::default();
        let id = board.add(CardDraft {
            description: "  Users can clear finished items.  ".into(),
            team: TeamDesign {
                architect_model: Some("  ".into()),
                architect_instructions: Some("Keep it small.".into()),
                workers: vec![Role {
                    name: "explorer".into(),
                    description: "Finds things.".into(),
                    instructions: "Read only.".into(),
                    model: Some("haiku".into()),
                    effort: None,
                    runs_on: None,
                }],
                ..TeamDesign::default()
            },
            ..draft("Clear completed")
        });
        let card = board.card(id).unwrap();
        assert_eq!(
            card.brief(),
            "Clear completed\n\nUsers can clear finished items."
        );
        let spec = card.spec();
        assert_eq!(spec.model, None, "a blank model means the CLI's default");
        assert_eq!(spec.team.len(), 1);
        // The person's own words only: each adapter adds how its CLI delegates to the team.
        assert_eq!(spec.instructions.as_deref(), Some("Keep it small."));
    }

    #[test]
    fn a_board_saved_before_there_were_providers_is_claudes() {
        let saved = r#"{ "cards": [{ "id": 1, "title": "Old", "description": "", "column": "backlog",
            "cwd": "/work", "team": { "architect_model": "opus", "workers": [] }, "session": "abc" }] }"#;
        let mut board: Board = serde_json::from_str(saved).unwrap();
        assert_eq!(board.card(1).unwrap().team.provider, "claude");
        // Nor was there fast mode, which it is not in.
        assert!(!board.card(1).unwrap().team.architect_fast);
        assert!(!board.card(1).unwrap().spec().fast);

        // Handing the card to another CLI leaves the old conversation behind.
        let mut draft = draft("Old");
        draft.team.provider = "codex".into();
        board.edit(1, draft.clone());
        let card = board.card(1).unwrap();
        assert_eq!(card.session, None);
        // It is kept with where it was had, for telling the next architect what was said.
        let moved = card.moved_from.clone().unwrap();
        assert_eq!(
            (moved.provider.as_str(), moved.session.as_deref()),
            ("claude", Some("abc"))
        );
        assert!(card.has_conversation());

        // On to a third with nothing said on the second, it is still the first's.
        board.card_mut(1).unwrap().run_on("gemini");
        assert_eq!(board.card(1).unwrap().moved_from, Some(moved));
        // Back where it was had, it is picked up as it was.
        board.card_mut(1).unwrap().run_on("claude");
        let card = board.card(1).unwrap();
        assert_eq!(card.session.as_deref(), Some("abc"));
        assert_eq!(card.moved_from, None);
        board.edit(1, draft.clone());

        // Any other edit keeps the conversation.
        board.card_mut(1).unwrap().session = Some("xyz".into());
        draft.title = "Renamed".into();
        board.edit(1, draft);
        assert_eq!(board.card(1).unwrap().session.as_deref(), Some("xyz"));
    }

    #[test]
    fn a_feature_is_due_for_the_archive_a_week_after_it_was_done() {
        let day = 24 * 60 * 60 * 1000;
        let mut board = Board::default();
        let (old, new, open) = (
            board.add(draft("old")),
            board.add(draft("new")),
            board.add(draft("open")),
        );
        board.move_card(old, Column::Done, None);
        board.move_card(new, Column::Done, None);
        let done = board.card(old).unwrap().here_since().unwrap();
        board.card_mut(new).unwrap().moves.last_mut().unwrap().at_ms = done + 3 * day;
        // The one never finished is left alone however old it gets.
        assert_eq!(board.card(open).unwrap().column, Column::Backlog);

        assert_eq!(board.archive_after_days(), Some(ARCHIVE_AFTER_DAYS));
        assert!(board.due_for_archive(done + 6 * day).is_empty());
        assert_eq!(board.due_for_archive(done + 7 * day), vec![old]);
        assert_eq!(board.due_for_archive(done + 10 * day), vec![old, new]);

        // What is put away is not due again, and is not moved about on the board.
        board.card_mut(old).unwrap().archived = Some(Archived::default());
        assert_eq!(board.due_for_archive(done + 10 * day), vec![new]);
        assert!(!board.move_card(old, Column::Backlog, None));

        board.archive_after = Some(0);
        assert_eq!(board.archive_after_days(), None);
        assert!(board.due_for_archive(done + 100 * day).is_empty());
        board.archive_after = Some(1);
        assert_eq!(board.due_for_archive(done + 4 * day), vec![new]);
    }
}
