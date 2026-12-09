//! One task, run with nobody there: a folder and a task in, the work done in that folder, and
//! a report of how it went and what it used out.
//!
//! This is how a program that measures coding agents drives one. It puts a task in a folder,
//! starts the agent, waits for it to say it is done, and then looks at the folder. Arbor's
//! board has no place in that, so the task is a card on a board of its own that nobody sees,
//! started with [`Command::RunUnattended`]. Everything else is as it is for a feature: the
//! same sessions, the same team, the same tools, the same history.
//!
//! The task is over when its architect hands the work over, which is when a feature's card
//! moves to review: the turn completed, no worker is still going, and the stages it was
//! given, if any, were all run. It has failed when the agent is gone before that, or a turn
//! ended in an error. With nobody to ask, anything an agent asks leave for is allowed, so
//! this is for a sandbox and nowhere else.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;

use crate::agent::{PermissionMode, ProviderStatus};
use crate::board::{CardDraft, Column, TeamDesign};
use crate::event::{Auth, NoticeLevel, TextKind, TurnOutcome};
use crate::hub::{Change, Command, Hub, RunView};
use crate::run::RunStatus;
use crate::spend::Line;
use crate::transcript::{Entry, ToolState};
use crate::tree::ROOT;

/// How long a provider is given to say whether its CLI is installed and signed in.
const PROVIDER_DEADLINE: Duration = Duration::from_secs(90);
/// How long the task has to stay over before it is taken to be: an architect that a worker
/// reports back to picks up again by itself a moment after its turn ended.
const SETTLE: Duration = Duration::from_secs(2);
/// How long the agents are given to go once they are told to.
const LEAVING: Duration = Duration::from_secs(15);
/// The most of one line of progress, in characters.
const MOST_OF_A_LINE: usize = 200;

/// One task to run.
#[derive(Debug, Clone)]
pub struct Task {
    /// The task, word for word as the architect is first told it.
    pub brief: String,
    /// The folder to do it in. The agents work in this folder itself.
    pub cwd: String,
    /// Who does it: the provider, the architect's model, and its workers and stages if it is
    /// given any. With none the architect brings in what help it sees fit, as for a feature.
    pub team: TeamDesign,
    /// Leave the one agent as its CLI has it: see [`Command::RunUnattended`].
    pub bare: bool,
    /// How long it may take. `None` is as long as it takes.
    pub timeout: Option<Duration>,
    /// Start it even when the CLI says nobody is signed in. A CLI handed a key in its
    /// environment may say so and work all the same, and one that cannot work fails its
    /// first turn, which fails the task.
    pub try_signed_out: bool,
}

/// How a task ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The architect handed the work over.
    Finished,
    /// It could not be started, its agent went before it was done, or a turn ended in an error.
    Failed,
    /// It was still going when its time was up, and was stopped there.
    TimedOut,
}

impl Outcome {
    /// What a program that ran the task exits with: 0 when it finished, and 124 when its time
    /// ran out, as `timeout` does.
    pub fn exit_code(self) -> u8 {
        match self {
            Self::Finished => 0,
            Self::Failed => 1,
            Self::TimedOut => 124,
        }
    }
}

/// Tokens and what they cost at list prices, added up.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Used {
    /// How many requests were made of the models. 0 when that is not known.
    pub requests: u64,
    /// Tokens read that were not in the cache, and not written to it.
    pub input: u64,
    /// Tokens read and written to the cache.
    pub cache_write: u64,
    /// Tokens read back from the cache.
    pub cache_read: u64,
    pub output: u64,
    /// Tokens a provider counted without saying which of the kinds above they were.
    pub unsplit: u64,
    /// What that costs at API list prices, where it is known. On a subscription nothing is
    /// billed per token and this says what the same work would have cost.
    pub cost_usd: Option<f64>,
}

impl Used {
    fn add(&mut self, line: &Line) {
        self.requests += line.requests;
        self.input += line.input;
        self.cache_write += line.cache_write;
        self.cache_read += line.cache_read;
        self.output += line.output;
        self.unsplit += line.unsplit;
        if let Some(cost) = line.cost_usd {
            *self.cost_usd.get_or_insert(0.0) += cost;
        }
    }
}

/// What one model was used for, over the whole task.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelUsed {
    /// The model's name as its provider gives it. `None` where the provider did not say.
    pub model: Option<String>,
    #[serde(flatten)]
    pub used: Used,
}

/// How a task went, for a program to read.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub result: Outcome,
    /// Why it did not finish, in a sentence. `None` when it did.
    pub problem: Option<String>,
    pub duration_ms: u64,
    /// The provider that ran it, by name: "claude", "codex".
    pub provider: String,
    /// The provider CLI's version, where it said.
    pub provider_version: Option<String>,
    /// The model the architect was asked to run on. `None` left the choice to the CLI.
    pub asked_model: Option<String>,
    /// The model the architect's session said it ran on.
    pub model: Option<String>,
    /// Who paid: "login" for the CLI's own sign-in, which is a subscription, "api_key" for a
    /// key billed per token, "unknown" where the CLI did not say.
    pub paid_by: String,
    /// How the team was set: "bare" for one agent left as its CLI has it, "own" for an
    /// architect left to bring in what help it sees fit, "set" for workers that were given.
    pub team: String,
    /// The names of the workers that were given, if any.
    pub workers: Vec<String>,
    /// How many agents worked on it, the architect among them.
    pub agents: usize,
    /// The provider's id for the architect's conversation.
    pub session: Option<String>,
    /// Everything used, added up.
    pub total: Used,
    /// The same split by model.
    pub by_model: Vec<ModelUsed>,
    /// The same split by agent and model, as the Spend tab shows it.
    pub by_agent: Vec<Line>,
    /// The last thing the architect said: as a rule, its account of what it did.
    pub last_words: Option<String>,
}

/// What is known of the task's card while it runs.
#[derive(Default)]
struct Seen {
    card: Option<u64>,
    column: Option<Column>,
    run: Option<RunView>,
    /// The last error that belongs to no card, which is how a start that failed is told.
    error: Option<String>,
    last_words: Option<String>,
    /// How far each entry of each agent's transcript has been told: 1 once it was begun, 2
    /// once it was done.
    told: HashMap<(usize, usize), u8>,
}

impl Seen {
    /// How the task ended, if it has: see the top of this file.
    fn over(&self) -> Option<(Outcome, Option<String>)> {
        let Some(run) = &self.run else {
            // Nothing was ever started: the hub said why in a notice.
            return self.error.clone().map(|why| (Outcome::Failed, Some(why)));
        };
        if run.status == RunStatus::Working {
            return None;
        }
        let failed = |why: String| Some((Outcome::Failed, Some(why)));
        match run.last_turn.as_ref().map(|turn| &turn.outcome) {
            Some(TurnOutcome::Failed(why)) => return failed(why.clone()),
            Some(TurnOutcome::Interrupted) => return failed("Its turn was interrupted.".into()),
            _ => {}
        }
        if self.column == Some(Column::Review) {
            return Some((Outcome::Finished, None));
        }
        if run.status == RunStatus::Ended {
            let why = self
                .error
                .clone()
                .unwrap_or_else(|| "Its agent stopped before it was done.".to_owned());
            return failed(why);
        }
        None
    }

    /// Take in one change, saying what of it is worth telling whoever is following along.
    fn take(&mut self, hub: &Hub, change: Change, told: &mut dyn FnMut(&str)) {
        match change {
            Change::Board { cards } => {
                // The board is this task's alone: its card is the only one worked in place.
                if let Some(card) = cards.iter().find(|card| card.in_place) {
                    self.card = Some(card.id);
                    self.column = Some(card.column);
                }
            }
            Change::Run { card, run } if Some(card) == self.card || self.card.is_none() => {
                self.card.get_or_insert(card);
                // With nobody there to ask, whatever is asked leave for is allowed.
                for approval in &run.approvals {
                    hub.command(Command::AnswerApproval {
                        id: card,
                        request: approval.id.clone(),
                        allow: true,
                    });
                }
                self.run = Some(*run);
            }
            Change::Transcript { card, node, items }
                if Some(card) == self.card || self.card.is_none() =>
            {
                let who = self.name_of(node);
                for item in items {
                    self.tell(&who, node, item.index, &item.entry, told);
                }
            }
            Change::Notice {
                level: NoticeLevel::Error,
                text,
            } => {
                told(&format!("arbor: {text}"));
                self.error = Some(text);
            }
            _ => {}
        }
    }

    fn name_of(&self, node: usize) -> String {
        self.run
            .as_ref()
            .and_then(|run| run.nodes.get(node))
            .map(|node| node.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| match node {
                ROOT => "architect".to_owned(),
                other => format!("agent {other}"),
            })
    }

    /// Say one entry of a transcript once it is worth saying: a tool as it is begun, and
    /// what an agent said once it has said all of it.
    fn tell(
        &mut self,
        who: &str,
        node: usize,
        index: usize,
        entry: &Entry,
        told: &mut dyn FnMut(&str),
    ) {
        let (stage, line) = match entry {
            Entry::Text {
                kind: TextKind::Assistant,
                text,
                streaming: false,
            } => {
                if node == ROOT && !text.trim().is_empty() {
                    self.last_words = Some(text.trim().to_owned());
                }
                (2, one_line(text))
            }
            Entry::Tool {
                name,
                summary,
                state,
            } => match state {
                ToolState::Running | ToolState::AwaitingApproval => {
                    (1, one_line(&format!("{name}: {summary}")))
                }
                ToolState::Done { is_error: true, .. } => {
                    (2, one_line(&format!("{name} failed: {summary}")))
                }
                _ => return,
            },
            Entry::Notice { level, text } if *level != NoticeLevel::Info => {
                if node == ROOT && *level == NoticeLevel::Error {
                    self.error = Some(text.clone());
                }
                (2, one_line(text))
            }
            Entry::TurnEnd(turn) => (
                2,
                format!(
                    "turn over: {} tokens in, {} out",
                    turn.input_tokens, turn.output_tokens
                ),
            ),
            _ => return,
        };
        let before = self.told.insert((node, index), stage).unwrap_or(0);
        if before < stage && !line.is_empty() {
            told(&format!("{who}: {line}"));
        }
    }
}

/// The first line of `text`, cut to what fits on one.
fn one_line(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default().trim();
    match line.chars().count() > MOST_OF_A_LINE {
        true => {
            let cut: String = line.chars().take(MOST_OF_A_LINE).collect();
            format!("{cut}…")
        }
        false => line.to_owned(),
    }
}

/// A name for the task's card, which nobody sees but the logs: the start of its first line.
fn title_of(brief: &str) -> String {
    let line: String = brief
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect();
    match line.trim() {
        "" => "Task".to_owned(),
        line => line.to_owned(),
    }
}

/// Wait until `provider` has said whether it can run agents. The error is why it cannot.
async fn ready(
    hub: &Hub,
    provider: &str,
    try_signed_out: bool,
    told: &mut dyn FnMut(&str),
) -> Result<Option<String>, String> {
    let deadline = Instant::now() + PROVIDER_DEADLINE;
    loop {
        let Some(snapshot) = hub.snapshot().await else {
            return Err("Arbor has shut down.".to_owned());
        };
        let Some(known) = snapshot.providers.iter().find(|known| known.id == provider) else {
            return Err(format!(
                "This copy of Arbor has no provider called \"{provider}\"."
            ));
        };
        match known.status {
            ProviderStatus::Ready => return Ok(known.version.clone()),
            ProviderStatus::Unavailable if known.needs_sign_in && try_signed_out => {
                told(&format!(
                    "arbor: {} says nobody is signed in. Trying it all the same.",
                    known.label
                ));
                return Ok(known.version.clone());
            }
            ProviderStatus::Unavailable => {
                return Err(known
                    .problem
                    .clone()
                    .unwrap_or_else(|| format!("{} cannot run agents here.", known.label)));
            }
            ProviderStatus::Checking if Instant::now() >= deadline => {
                return Err(format!(
                    "{} did not say whether it can run agents.",
                    known.label
                ));
            }
            ProviderStatus::Checking => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

/// Run `task` on `hub` and wait for it to be over. `told` is given a line for each thing
/// worth following as it happens. The hub should have a board of its own: the task's card is
/// taken to be the only one of its kind there.
pub async fn run(hub: &Hub, task: Task, told: &mut dyn FnMut(&str)) -> Report {
    let started = Instant::now();
    let mut report = Report {
        result: Outcome::Failed,
        problem: None,
        duration_ms: 0,
        provider: task.team.provider.clone(),
        provider_version: None,
        asked_model: task.team.architect_model.clone(),
        model: None,
        paid_by: "unknown".to_owned(),
        team: match (task.bare, task.team.workers.is_empty()) {
            (true, _) => "bare",
            (false, true) => "own",
            (false, false) => "set",
        }
        .to_owned(),
        workers: task
            .team
            .workers
            .iter()
            .map(|role| role.name.clone())
            .collect(),
        agents: 0,
        session: None,
        total: Used::default(),
        by_model: Vec::new(),
        by_agent: Vec::new(),
        last_words: None,
    };

    match ready(hub, &task.team.provider, task.try_signed_out, told).await {
        Ok(version) => report.provider_version = version,
        Err(why) => {
            told(&format!("arbor: {why}"));
            report.problem = Some(why);
            report.duration_ms = started.elapsed().as_millis() as u64;
            return report;
        }
    }

    let mut updates = hub.subscribe();
    let deadline = task.timeout.map(|timeout| Instant::now() + timeout);
    hub.command(Command::RunUnattended {
        draft: CardDraft {
            title: title_of(&task.brief),
            description: task.brief.clone(),
            images: Vec::new(),
            cwd: task.cwd.clone(),
            team: task.team.clone(),
            // Nothing is asked for: there is nobody to ask.
            permission_mode: PermissionMode::Bypass,
            ticket: None,
        },
        bare: task.bare,
    });

    let mut seen = Seen::default();
    // Since when the task has looked over, which it has to for a while before it is.
    let mut over_since: Option<Instant> = None;
    let (result, problem) = loop {
        let now = Instant::now();
        if let Some((outcome, why)) = seen.over() {
            match over_since {
                Some(since) if now.duration_since(since) >= SETTLE => break (outcome, why),
                Some(_) => {}
                None => over_since = Some(now),
            }
        } else {
            over_since = None;
        }
        if deadline.is_some_and(|deadline| now >= deadline) {
            break (
                Outcome::TimedOut,
                Some("It did not finish in the time it was given.".to_owned()),
            );
        }
        // Wake for whichever comes first: a change, the end of the wait, the time being up.
        let mut wait = Duration::from_secs(3600);
        if let Some(since) = over_since {
            wait = wait.min(SETTLE.saturating_sub(now.duration_since(since)));
        }
        if let Some(deadline) = deadline {
            wait = wait.min(deadline.saturating_duration_since(now));
        }
        match tokio::time::timeout(wait.max(Duration::from_millis(10)), updates.recv()).await {
            Ok(Ok(update)) => seen.take(hub, update.change, told),
            // Too far behind to have seen everything: look at how things stand instead.
            Ok(Err(RecvError::Lagged(_))) => {
                if let Some(snapshot) = hub.snapshot().await {
                    seen.take(
                        hub,
                        Change::Board {
                            cards: snapshot.cards,
                        },
                        told,
                    );
                    for run in snapshot.runs {
                        seen.take(
                            hub,
                            Change::Run {
                                card: run.card,
                                run: Box::new(run.run),
                            },
                            told,
                        );
                    }
                }
            }
            Ok(Err(RecvError::Closed)) => {
                break (Outcome::Failed, Some("Arbor shut down.".to_owned()));
            }
            Err(_) => {}
        }
    };

    // Whatever is left of it goes now, so that its logs are whole when they are added up.
    if let Some(card) = seen.card {
        hub.command(Command::StopCard { id: card });
        let gone = Instant::now() + LEAVING;
        while seen.run.as_ref().is_some_and(|run| run.live) && Instant::now() < gone {
            if let Ok(Ok(update)) =
                tokio::time::timeout(Duration::from_millis(200), updates.recv()).await
            {
                seen.take(hub, update.change, &mut |_| {});
            }
        }
    }

    report.result = result;
    report.problem = problem;
    report.last_words = seen.last_words.take();
    if let Some(run) = &seen.run {
        report.agents = run.nodes.len();
        if let Some(info) = &run.info {
            report.session = Some(info.session_id.clone());
            report.model = info.model.clone();
            report.provider_version = info
                .provider_version
                .clone()
                .or(report.provider_version.take());
            report.paid_by = match &info.auth {
                Auth::Login => "login",
                Auth::ApiKey(_) => "api_key",
                Auth::Unknown => "unknown",
            }
            .to_owned();
        }
    }
    if let Some(card) = seen.card {
        match hub.read_spend(Some(card)).await {
            Ok(spend) => {
                report.by_agent = spend
                    .into_iter()
                    .filter(|feature| feature.card == card)
                    .flat_map(|feature| feature.lines)
                    .collect();
            }
            Err(why) => told(&format!("arbor: what it used could not be added up: {why}")),
        }
    }
    let mut by_model: BTreeMap<Option<String>, Used> = BTreeMap::new();
    for line in &report.by_agent {
        report.total.add(line);
        by_model.entry(line.model.clone()).or_default().add(line);
    }
    report.by_model = by_model
        .into_iter()
        .map(|(model, used)| ModelUsed { model, used })
        .collect();
    report.duration_ms = started.elapsed().as_millis() as u64;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_of_progress_is_cut_and_only_the_first_is_kept() {
        assert_eq!(one_line("  done\nand more"), "done");
        let long = "x".repeat(MOST_OF_A_LINE + 50);
        let cut = one_line(&long);
        assert_eq!(cut.chars().count(), MOST_OF_A_LINE + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn the_card_is_named_after_the_start_of_the_task() {
        assert_eq!(
            title_of("Fix the build\n\nIt fails on Linux."),
            "Fix the build"
        );
        assert_eq!(title_of("   \n"), "Task");
        assert_eq!(title_of(&"y".repeat(200)).chars().count(), 60);
    }

    #[test]
    fn a_task_that_finished_exits_with_nothing_and_one_out_of_time_as_timeout_does() {
        assert_eq!(Outcome::Finished.exit_code(), 0);
        assert_eq!(Outcome::Failed.exit_code(), 1);
        assert_eq!(Outcome::TimedOut.exit_code(), 124);
    }
}
