//! Agents run by a schedule on tasks of their own: see [`crate::schedule::AgentJob`].
//!
//! Each time such a schedule comes due, the application makes a card for the run and starts
//! the schedule's agent as that card's lead, in the schedule's folder itself, set up as the
//! library has the agent now, with the task as its first message. The card is kept off the
//! board: it belongs to its schedule, which remembers it with the run, and it goes once the
//! schedule no longer remembers that run. What the session does is kept as any feature's is,
//! so the person can open a run and read all of it, and continue it if they want.
//!
//! While the scheduled turn lasts nobody is there to approve anything, so whatever the agent
//! asks leave for is refused, and it is told so in its task. Its last words are kept with the
//! schedule as its report, and once it has handed over, stopped or run out of time its session
//! is stopped. Continued by the person later, it is an ordinary session that asks them.
//!
//! An agent on a local model has no session of its own to show: the application runs it, and
//! keeps only its report and what it did.
//!
//! A schedule that runs a workflow has a run of the same kind, with the workflow's team in
//! the lone agent's place: the card is laid out by the workflow as a feature that picked it
//! is, and its architect takes the task through the workflow's stages with its workers. The
//! run is over when the architect hands over after the last stage, and has longer to get
//! there than one agent has.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{Notify, mpsc};

use super::{Message, RunningJob, State, now_ms};
use crate::agent::{PermissionMode, ProviderStatus};
use crate::board::{CardDraft, TeamDesign};
use crate::event::{AgentEvent, NoticeLevel, SubagentOutcome, TextKind, TurnOutcome};
use crate::library::LibraryAgent;
use crate::local::worker::{self, Answers, Outside};
use crate::outside;
use crate::schedule::{AgentJob, MOST_STEPS, Schedule, ScheduleRun};
use crate::transcript::Entry;

/// How often, at most, an interface is told what a running agent is doing now.
const TOLD_EVERY: Duration = Duration::from_secs(1);
/// The most of one step that is kept, in characters.
const MOST_OF_A_STEP: usize = 160;

/// How long a workflow's team has for one run: several agents, working in stages, need more
/// than the one agent a schedule otherwise runs.
pub(super) const TEAM_DEADLINE_SECS: u64 = 3 * 60 * 60;

/// How a step begins that the agent asked leave for and was refused.
pub(super) const REFUSED: &str = "Refused, with nobody there to ask";

/// How an agent at work for a schedule is reached, which is how it is stopped.
enum Running {
    /// The lead of this card, run as any feature's is.
    Card(u64),
    /// A model on the person's own computer, which the application runs itself.
    Local(Arc<Notify>),
}

/// Keep `step` among the `steps` of a run, as much of it as is kept, and return that much.
pub(super) fn kept(steps: &mut Vec<String>, step: &str) -> String {
    let step: String = step
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(MOST_OF_A_STEP)
        .collect();
    if steps.len() + 1 < MOST_STEPS {
        steps.push(step.clone());
    } else if steps.len() < MOST_STEPS {
        steps.push("And more after this, which is not kept.".to_owned());
    }
    step
}

/// A tool an agent used, as a step: its name, and what it did with it.
pub(super) fn used(name: &str, summary: &str) -> String {
    match summary.trim() {
        "" => name.to_owned(),
        summary => format!("{name}: {summary}"),
    }
}

/// An agent at work for a schedule.
pub(super) struct Job {
    /// Tells this run apart from an earlier one of the same schedule. For a card, the
    /// generation its session was started as.
    generation: u64,
    control: Running,
    since_ms: u64,
    /// What it is doing now, as last heard.
    doing: Option<String>,
    /// When an interface was last told so.
    told: Option<Instant>,
    /// The token it reaches the application's tools with, to withdraw when it is done.
    token: Option<String>,
    /// The person stopped it.
    stopped: bool,
    /// What it did so far, for an agent run as a card.
    steps: Vec<String>,
    /// Its last words so far, for an agent run as a card.
    report: String,
}

impl Job {
    /// The card it is at work as, if it is one.
    fn card(&self) -> Option<u64> {
        match self.control {
            Running::Card(card) => Some(card),
            Running::Local(_) => None,
        }
    }
}

impl State {
    /// Run a schedule's agent now. With `by_hand`, the person asked for it, and is told if it
    /// is at work already; a timer coming due again while it is passes over in silence, as a
    /// run that overlapped the last would only get in its way.
    pub(super) fn fire_job(&mut self, schedule: &Schedule, by_hand: bool) {
        if self.jobs.contains_key(&schedule.id) {
            if by_hand {
                self.notify(NoticeLevel::Info, "It is still at work from the last time.");
            }
            return;
        }
        if let Err(why) = self.start_job(schedule) {
            let note = format!("Not started: {why}");
            let what = match schedule.job.as_ref().and_then(|job| job.workflow) {
                _ if schedule.trial => "The workflow was not run.",
                Some(_) => "A scheduled workflow was not run.",
                None => "A scheduled agent was not run.",
            };
            self.notify(NoticeLevel::Warn, &format!("{what} {why}"));
            self.ran(schedule.id, ScheduleRun::noted(now_ms(), false, note));
        }
        self.schedules_dirty = true;
    }

    fn start_job(&mut self, schedule: &Schedule) -> Result<(), String> {
        let Some(job) = &schedule.job else {
            return Err("This schedule runs no agent.".to_owned());
        };
        if let Some(workflow) = job.workflow {
            return self.start_team_job(schedule, job, workflow);
        }
        let Some(agent) = self.board.agent(job.agent).cloned() else {
            return Err("Its agent is no longer in the library.".to_owned());
        };
        if !Path::new(&job.cwd).is_dir() {
            return Err(format!("The folder {} does not exist.", job.cwd));
        }
        if agent.provider.as_deref() == Some(crate::local::PROVIDER) {
            return self.start_local_job(
                schedule.id,
                schedule.task(),
                &agent,
                &job.cwd,
                job.permission_mode,
            );
        }
        // An agent set to run on whatever its feature runs on has no feature here: it runs on
        // the first CLI that is ready.
        let on = match &agent.provider {
            Some(provider) => provider.clone(),
            None => self
                .providers
                .iter()
                .find(|known| known.status == ProviderStatus::Ready)
                .or(self.providers.first())
                .map(|known| known.id.clone())
                .unwrap_or_default(),
        };
        if self.provider(&on).is_none() {
            return Err(format!(
                "\"{on}\", which {} runs on, is not available.",
                agent.name
            ));
        }
        let chosen = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
        // The agent alone, as the library has it now. With no model picked, its CLI's own
        // default, as for a feature's architect.
        let team = TeamDesign {
            provider: on,
            architect_model: chosen(&agent.model),
            architect_effort: chosen(&agent.effort),
            architect_instructions: chosen(&Some(agent.instructions.trim().to_owned())),
            ..TeamDesign::default()
        };
        self.start_card_job(schedule, job, &agent.name, team, outside::DEADLINE_SECS)
    }

    /// Run a schedule's workflow: its team, laid out as the workflow has it now, on the
    /// provider the workflow names, or where that one is gone on the first CLI that is ready.
    fn start_team_job(
        &mut self,
        schedule: &Schedule,
        job: &AgentJob,
        workflow: u64,
    ) -> Result<(), String> {
        let Some(workflow) = self.board.workflow(workflow).cloned() else {
            return Err("Its workflow is no longer there.".to_owned());
        };
        if !Path::new(&job.cwd).is_dir() {
            return Err(format!("The folder {} does not exist.", job.cwd));
        }
        let named = workflow.team.provider.clone();
        let on = match self.provider(&named) {
            Some(_) => named.clone(),
            // One a local model leads runs on it or not at all: starting it says why not.
            None if named == crate::local::PROVIDER => named.clone(),
            None => self
                .providers
                .iter()
                .find(|known| known.status == ProviderStatus::Ready)
                .or(self.providers.first())
                .map(|known| known.id.clone())
                .unwrap_or_default(),
        };
        if self.provider(&on).is_none() {
            return Err(format!(
                "\"{named}\", which the workflow {} runs on, is not available.",
                workflow.name
            ));
        }
        // Its models are names of the CLI it was made for, and mean nothing to another.
        let same_kind = self.same_kind(&named, &on);
        let onto = TeamDesign {
            provider: on,
            ..TeamDesign::default()
        };
        let team = workflow.team_for(&onto, same_kind);
        self.start_card_job(schedule, job, &workflow.name, team, TEAM_DEADLINE_SECS)
    }

    /// Make the card a run of `schedule` is had as, and start `team` on its task: one agent
    /// alone as its lead, or a workflow's architect with its workers. `name` is what is run.
    fn start_card_job(
        &mut self,
        schedule: &Schedule,
        job: &AgentJob,
        name: &str,
        team: TeamDesign,
        deadline_secs: u64,
    ) -> Result<(), String> {
        let card = self.board.add(CardDraft {
            images: Vec::new(),
            title: name.to_owned(),
            description: schedule.task(),
            cwd: job.cwd.clone(),
            team,
            permission_mode: job.permission_mode,
            ticket: None,
        });
        if let Some(saved) = self.board.card_mut(card) {
            saved.schedule = Some(schedule.id);
            // It works in the folder the person chose for it, beside whatever else is there.
            saved.own_copy = false;
        }
        self.board_dirty = true;
        let generation = match self.launch(card, false) {
            Ok(()) => self
                .runs
                .get(&card)
                .filter(|t| t.run.is_live())
                .map(|t| t.generation),
            Err(why) => {
                self.remove_card(card);
                return Err(why);
            }
        };
        let Some(generation) = generation else {
            let why = self.last_said(card);
            self.remove_card(card);
            return Err(format!("{name} could not be started. {why}")
                .trim()
                .to_owned());
        };
        self.jobs.insert(
            schedule.id,
            Job {
                generation,
                control: Running::Card(card),
                since_ms: now_ms(),
                doing: None,
                told: None,
                token: None,
                stopped: false,
                steps: Vec::new(),
                report: String::new(),
            },
        );
        // However long it goes on, it is stopped when its time is up.
        let (messages, id) = (self.messages.clone(), schedule.id);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(deadline_secs)).await;
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::JobOverdue {
                    schedule: id,
                    generation,
                });
            }
        });
        Ok(())
    }

    /// The last notice in the session of `card`, which says why its agent did not start.
    pub(super) fn last_said(&self, card: u64) -> String {
        let Some(tracked) = self.runs.get(&card) else {
            return String::new();
        };
        let items = tracked.run.tree.root().transcript.items();
        items
            .iter()
            .rev()
            .find_map(|item| match &item.entry {
                Entry::Notice { text, .. } => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The schedule whose run is the session of `card` started as `generation`, while that
    /// run is at work for it.
    fn job_as(&self, card: u64, generation: u64) -> Option<u64> {
        let mut jobs = self.jobs.iter();
        jobs.find(|(_, job)| job.card() == Some(card) && job.generation == generation)
            .map(|(id, _)| *id)
    }

    /// Note what the agent of a schedule's run did, as the session of `card` reports it.
    /// Returns the permission request to refuse, since nobody is there to be asked it.
    pub(super) fn job_saw(
        &mut self,
        card: u64,
        generation: u64,
        event: &AgentEvent,
    ) -> Option<String> {
        let schedule = self.job_as(card, generation)?;
        let job = self.jobs.get_mut(&schedule)?;
        let (step, refused) = match event {
            // Its last word is its report.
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
        let doing = kept(&mut job.steps, &step);
        self.job_doing(schedule, generation, doing);
        refused
    }

    /// The session of `card` has had something happen that may end its schedule's run:
    /// `turn` is how a turn that just finished went, `handed_over` that its agent is done and
    /// nothing is left going, `exited` that its agent is gone.
    pub(super) fn job_turn_over(
        &mut self,
        card: u64,
        generation: u64,
        turn: Option<TurnOutcome>,
        handed_over: bool,
        exited: bool,
    ) {
        let Some(schedule) = self.job_as(card, generation) else {
            return;
        };
        let outcome = match turn {
            _ if exited => Err("its agent stopped before it finished".to_owned()),
            Some(TurnOutcome::Interrupted) => Err("it was stopped".to_owned()),
            Some(TurnOutcome::Failed(why)) => Err(why),
            _ if handed_over => Ok(()),
            _ => return,
        };
        self.card_job_over(schedule, outcome);
    }

    /// The time a schedule's run is given is up. If it is still at work, it is stopped there.
    pub(super) fn job_overdue(&mut self, schedule: u64, generation: u64) {
        if self
            .jobs
            .get(&schedule)
            .is_some_and(|job| job.generation == generation && job.card().is_some())
        {
            self.card_job_over(
                schedule,
                Err("it did not finish in the time it is given".to_owned()),
            );
        }
    }

    /// The run of `schedule` that is had as a card is over, with what it did as it went.
    fn card_job_over(&mut self, schedule: u64, outcome: Result<(), String>) {
        let Some(mut job) = self.jobs.remove(&schedule) else {
            return;
        };
        let (report, steps) = (
            std::mem::take(&mut job.report),
            std::mem::take(&mut job.steps),
        );
        self.job_done(schedule, job, outcome, report, steps);
    }

    /// The card a run of a schedule was had as is going. If that run is still at work, it is
    /// over, as stopped; and the schedule no longer has the card to show for it.
    pub(super) fn card_going(&mut self, card: u64) {
        let at_work = self.jobs.iter().find(|(_, job)| job.card() == Some(card));
        if let Some(schedule) = at_work.map(|(id, _)| *id) {
            if let Some(job) = self.jobs.get_mut(&schedule) {
                job.stopped = true;
            }
            self.card_job_over(schedule, Err("it was stopped".to_owned()));
        }
        for saved in &mut self.board.schedules {
            for run in saved.runs_mut().filter(|run| run.card == Some(card)) {
                run.card = None;
                self.schedules_dirty = true;
            }
        }
    }

    /// What a schedule's agent is doing now, as it said so.
    pub(super) fn job_doing(&mut self, schedule: u64, generation: u64, doing: String) {
        let Some(job) = self
            .jobs
            .get_mut(&schedule)
            .filter(|job| job.generation == generation)
        else {
            return;
        };
        job.doing = Some(doing);
        // A busy agent does many things a second, and the whole list of schedules is what is
        // sent each time.
        if job.told.is_none_or(|told| told.elapsed() >= TOLD_EVERY) {
            job.told = Some(Instant::now());
            self.schedules_dirty = true;
        }
    }

    /// A schedule's agent on a local model is done, or gave up: keep how it went with the
    /// schedule.
    pub(super) fn job_finished(
        &mut self,
        schedule: u64,
        generation: u64,
        outcome: Result<(), String>,
        report: String,
        steps: Vec<String>,
    ) {
        if self
            .jobs
            .get(&schedule)
            .is_none_or(|job| job.generation != generation)
        {
            return;
        }
        let Some(job) = self.jobs.remove(&schedule) else {
            return;
        };
        self.job_done(schedule, job, outcome, report, steps);
    }

    /// Keep how a schedule's run went with the schedule, and stop what is left of it.
    fn job_done(
        &mut self,
        schedule: u64,
        job: Job,
        outcome: Result<(), String>,
        report: String,
        steps: Vec<String>,
    ) {
        self.withdraw(job.token.as_deref());
        if let Some(card) = job.card() {
            // Nothing lingers until the next run. Its conversation stays, to be read or
            // continued, and from here on whoever continues it is asked as anybody is.
            self.forget_callers(card, job.generation);
            self.stop_card(card);
        }
        // What it asked leave for and was refused, which the person may want to allow.
        let refused = steps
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
        let saved = self
            .board
            .schedules
            .iter()
            .find(|saved| saved.id == schedule);
        let how = match saved.is_some_and(|saved| saved.trial) {
            true => "run by hand",
            false => "run by a schedule",
        };
        let who = saved
            .and_then(|saved| saved.job.as_ref())
            .and_then(|job| match job.workflow {
                Some(workflow) => self.board.workflow(workflow).map(|w| w.name.clone()),
                None => self.board.agent(job.agent).map(|agent| agent.name.clone()),
            })
            .unwrap_or_else(|| "A scheduled agent".to_owned());
        if outcome.is_err() && !job.stopped {
            self.notify(NoticeLevel::Warn, &format!("{who}, {how}: {note}"));
        }
        let run = ScheduleRun {
            report: Some(report).filter(|report| !report.trim().is_empty()),
            steps,
            took_ms: Some(now_ms().saturating_sub(job.since_ms)),
            card: job.card(),
            ..ScheduleRun::noted(job.since_ms, outcome.is_ok(), note)
        };
        self.ran(schedule, run);
        self.schedules_dirty = true;
    }

    /// Keep `run` with `schedule`, and let go of the cards of the runs it no longer remembers.
    fn ran(&mut self, schedule: u64, run: ScheduleRun) {
        let Some(saved) = self.board.schedule_mut(schedule) else {
            return;
        };
        saved.ran(run);
        self.board_dirty = true;
        self.schedules_dirty = true;
        self.forget_runs_gone(schedule);
    }

    /// Take away the cards of `schedule`'s runs that it no longer remembers, unless one is at
    /// work: for it now, or because the person went on with it.
    fn forget_runs_gone(&mut self, schedule: u64) {
        let Some(saved) = self
            .board
            .schedules
            .iter()
            .find(|saved| saved.id == schedule)
        else {
            return;
        };
        let at_work = self.jobs.get(&schedule).and_then(Job::card);
        let gone: Vec<u64> = self
            .board
            .cards
            .iter()
            .filter(|card| card.schedule == Some(schedule) && Some(card.id) != at_work)
            .filter(|card| !saved.keeps(card.id))
            .filter(|card| !self.runs.get(&card.id).is_some_and(|t| t.run.is_live()))
            .map(|card| card.id)
            .collect();
        for card in gone {
            self.remove_card(card);
        }
    }

    /// Run a schedule's agent that runs on a local model: the application asks the model what
    /// to do next and does it, as it does for a feature's local workers. Nobody is there to
    /// approve anything here either, so what it would have to ask leave for is refused.
    fn start_local_job(
        &mut self,
        schedule: u64,
        task: String,
        agent: &LibraryAgent,
        cwd: &str,
        permission: PermissionMode,
    ) -> Result<(), String> {
        let (http, work, model) = self.local_job(agent, cwd, permission, task)?;
        self.generation += 1;
        let generation = self.generation;
        let stop = Arc::new(Notify::new());
        let answers = Answers::default();
        let (told, mut events) = mpsc::unbounded_channel();
        let outside = Outside {
            events: told,
            answers: answers.clone(),
            stop: stop.clone(),
        };
        self.jobs.insert(
            schedule,
            Job {
                generation,
                control: Running::Local(stop),
                since_ms: now_ms(),
                doing: None,
                told: None,
                token: None,
                stopped: false,
                steps: Vec::new(),
                report: String::new(),
            },
        );

        let messages = self.messages.clone();
        tokio::spawn(async move {
            let tell = |message: Message| {
                messages
                    .upgrade()
                    .is_some_and(|messages| messages.send(message).is_ok())
            };
            // What it does as it does it, until it is done and has no more to say.
            let watching = async {
                let mut steps: Vec<String> = Vec::new();
                while let Some(event) = events.recv().await {
                    let step = match event {
                        AgentEvent::PermissionRequest(request) => {
                            let waiting = answers
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .remove(&request.id);
                            if let Some(answer) = waiting {
                                let _ = answer.send(false);
                            }
                            format!("{REFUSED}: {}", request.detail.trim())
                        }
                        AgentEvent::ToolCall { name, summary, .. } => match summary.trim() {
                            "" => name,
                            summary => format!("{name}: {summary}"),
                        },
                        _ => continue,
                    };
                    let doing = kept(&mut steps, &step);
                    tell(Message::JobDoing {
                        schedule,
                        generation,
                        doing,
                    });
                }
                steps
            };
            let (done, steps) = tokio::join!(worker::run(&http, work, outside), watching);
            let (outcome, report) = match done.outcome {
                SubagentOutcome::Completed => (Ok(()), done.report),
                SubagentOutcome::Stopped | SubagentOutcome::Failed => {
                    let why = done.report.trim().trim_end_matches('.');
                    let why = if why.is_empty() { "It gave up" } else { why };
                    (
                        Err(format!("{why} (it runs on the local model {model})")),
                        String::new(),
                    )
                }
            };
            tell(Message::JobFinished {
                schedule,
                generation,
                outcome,
                report,
                steps,
            });
        });
        Ok(())
    }

    /// Stop every schedule's agent that runs on a local model, as local models are switched
    /// off.
    pub(super) fn stop_local_jobs(&mut self) {
        for job in self.jobs.values_mut() {
            if let Running::Local(stop) = &job.control {
                job.stopped = true;
                stop.notify_one();
            }
        }
    }

    /// Stop a schedule's agent, as the person asked. How far it got is kept when it has gone.
    pub(super) fn stop_job(&mut self, schedule: u64) {
        let Some(job) = self.jobs.get_mut(&schedule) else {
            return;
        };
        job.stopped = true;
        match &job.control {
            Running::Local(stop) => stop.notify_one(),
            Running::Card(_) => self.card_job_over(schedule, Err("it was stopped".to_owned())),
        }
    }

    /// Stop the agents of schedules that are no longer there, stop waiting for those
    /// schedules to come due, and take away the cards of their runs.
    pub(super) fn forget_schedules_gone(&mut self) {
        let schedules = &self.board.schedules;
        let there = |id: &u64| schedules.iter().any(|schedule| schedule.id == *id);
        self.due.retain(|id, _| there(id));
        let gone: Vec<u64> = self.jobs.keys().copied().filter(|id| !there(id)).collect();
        let runs: Vec<u64> = self
            .board
            .cards
            .iter()
            .filter(|card| card.schedule.is_some_and(|id| !there(&id)))
            .map(|card| card.id)
            .collect();
        for id in gone {
            if let Some(job) = self.jobs.remove(&id) {
                if let Running::Local(stop) = &job.control {
                    stop.notify_one();
                }
                self.withdraw(job.token.as_deref());
            }
        }
        // Their sessions are stopped with them.
        for card in runs {
            self.remove_card(card);
        }
        self.schedules_dirty = true;
    }

    /// The application is closing: its schedules' agents go with it, and each schedule says so.
    pub(super) fn stop_jobs(&mut self) {
        let jobs: Vec<(u64, Job)> = self.jobs.drain().collect();
        for (id, job) in jobs {
            match &job.control {
                Running::Local(stop) => stop.notify_one(),
                Running::Card(card) => {
                    self.forget_callers(*card, job.generation);
                    self.stop_card(*card);
                }
            }
            self.withdraw(job.token.as_deref());
            let run = ScheduleRun {
                took_ms: Some(now_ms().saturating_sub(job.since_ms)),
                card: job.card(),
                ..ScheduleRun::noted(
                    job.since_ms,
                    false,
                    "Stopped before it finished: Arbor was closed.".to_owned(),
                )
            };
            self.ran(id, run);
        }
    }

    /// The schedule's agent as an interface is shown it, while it is at work.
    pub(super) fn running_job(&self, schedule: u64) -> Option<RunningJob> {
        self.jobs.get(&schedule).map(|job| RunningJob {
            since_ms: job.since_ms,
            doing: job.doing.clone(),
            card: job.card(),
        })
    }

    /// The schedule whose agent is at work as the run numbered `generation`, if one is.
    pub(super) fn schedule_run_as(&self, generation: u64) -> Option<u64> {
        let mut jobs = self.jobs.iter();
        jobs.find(|(_, job)| job.generation == generation)
            .map(|(id, _)| *id)
    }

    /// Take back a token the application's tools were reached with.
    fn withdraw(&mut self, token: Option<&str>) {
        if let Some(token) = token {
            self.callers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(token);
        }
    }
}
