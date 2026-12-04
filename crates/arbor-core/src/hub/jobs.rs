//! Agents run by a schedule on tasks of their own: see [`crate::schedule::AgentJob`].
//!
//! Such an agent belongs to no feature. The application starts it afresh each time its schedule
//! comes due, in the schedule's folder, set up as the library has the agent now; watches what
//! it does; and keeps its last words with the schedule as its report. Nobody is there to
//! approve anything, so whatever it asks leave for is refused, and it is told so in its task.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{Notify, mpsc};

use super::{Caller, Message, OUTSIDE, RunningJob, State, now_ms};
use crate::agent::{AgentController, AgentSpec, PermissionMode, ProviderStatus};
use crate::event::{AgentEvent, NoticeLevel, SubagentOutcome, TextKind, TurnOutcome};
use crate::library::LibraryAgent;
use crate::local::worker::{self, Answers, Outside};
use crate::outside;
use crate::schedule::{MOST_STEPS, Schedule, ScheduleRun};

/// How often, at most, an interface is told what a running agent is doing now.
const TOLD_EVERY: Duration = Duration::from_secs(1);
/// The most of one step that is kept, in characters.
const MOST_OF_A_STEP: usize = 160;

/// How a step begins that the agent asked leave for and was refused.
const REFUSED: &str = "Refused, with nobody there to ask";

/// How an agent at work for a schedule is reached, which is how it is stopped.
enum Running {
    /// An agent of a CLI.
    Agent(AgentController),
    /// A model on the person's own computer, which the application runs itself.
    Local(Arc<Notify>),
}

impl Running {
    fn stop(&self) {
        match self {
            Running::Agent(control) => control.shutdown(),
            Running::Local(stop) => stop.notify_one(),
        }
    }
}

/// Keep `step` among the `steps` of a run, as much of it as is kept, and return that much.
fn kept(steps: &mut Vec<String>, step: &str) -> String {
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

/// An agent at work for a schedule.
pub(super) struct Job {
    /// Tells this run apart from an earlier one of the same schedule.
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
            self.notify(
                NoticeLevel::Warn,
                &format!("A scheduled agent was not run. {why}"),
            );
            if let Some(saved) = self.board.schedule_mut(schedule.id) {
                saved.ran(ScheduleRun::noted(now_ms(), false, note));
            }
            self.board_dirty = true;
        }
        self.schedules_dirty = true;
    }

    fn start_job(&mut self, schedule: &Schedule) -> Result<(), String> {
        let Some(job) = &schedule.job else {
            return Err("This schedule runs no agent.".to_owned());
        };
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
        let Some(provider) = self.provider(&on) else {
            return Err(format!(
                "\"{on}\", which {} runs on, is not available.",
                agent.name
            ));
        };
        // With no model picked, the one the provider's own list calls its default, as for a
        // worker the application runs for a team.
        let usual = self
            .providers
            .iter()
            .find(|known| known.id == on)
            .and_then(|known| known.models.iter().find(|model| model.default))
            .map(|model| model.id.clone());
        let chosen = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());

        self.generation += 1;
        let generation = self.generation;
        // It may use the application's tools as a program outside would: add a feature to the
        // board, ask a session something. It has no feature of its own to keep notes on.
        let own = self.tool_server_for(Caller {
            card: OUTSIDE,
            generation,
            may_ask: true,
        });
        let token = own.as_ref().map(|(_, token)| token.clone());
        let mut spec = AgentSpec {
            model: chosen(&agent.model).or(usual),
            effort: chosen(&agent.effort),
            permission_mode: job.permission_mode,
            instructions: Some(agent.instructions.trim().to_owned()).filter(|own| !own.is_empty()),
            ephemeral: true,
            ..AgentSpec::new(job.cwd.as_str())
        };
        spec.tool_servers = own.into_iter().map(|(server, _)| server).collect();
        spec.tool_servers
            .extend(self.servers_for(provider.as_ref()).0);

        let started = match provider.spawn(&spec) {
            Ok(started) => started,
            Err(error) => {
                self.withdraw(token.as_deref());
                return Err(format!("{} could not be started: {error}", agent.name));
            }
        };
        let (control, mut events) = started.split();
        self.jobs.insert(
            schedule.id,
            Job {
                generation,
                control: Running::Agent(control.clone()),
                since_ms: now_ms(),
                doing: None,
                told: None,
                token,
                stopped: false,
            },
        );

        let messages = self.messages.clone();
        let (id, task) = (schedule.id, schedule.task());
        tokio::spawn(async move {
            control.prompt(task);
            let tell = |message: Message| {
                messages
                    .upgrade()
                    .is_some_and(|messages| messages.send(message).is_ok())
            };
            let deadline =
                tokio::time::Instant::now() + Duration::from_secs(outside::DEADLINE_SECS);
            // Its last word is its report.
            let mut report = String::new();
            let mut steps: Vec<String> = Vec::new();
            let outcome: Result<(), String> = loop {
                let step = match tokio::time::timeout_at(deadline, events.recv()).await {
                    Err(_) => break Err("it did not finish in the time it is given".to_owned()),
                    Ok(None) | Ok(Some(AgentEvent::Exited { .. })) => {
                        break Err("its agent stopped before it finished".to_owned());
                    }
                    Ok(Some(AgentEvent::TurnFinished(turn))) => match turn.outcome {
                        TurnOutcome::Completed => break Ok(()),
                        TurnOutcome::Interrupted => break Err("it was stopped".to_owned()),
                        TurnOutcome::Failed(why) => break Err(why),
                    },
                    Ok(Some(AgentEvent::Text {
                        kind: TextKind::Assistant,
                        text,
                        parent: None,
                        ..
                    })) => {
                        report = text;
                        continue;
                    }
                    // Nobody is there to say yes.
                    Ok(Some(AgentEvent::PermissionRequest(request))) => {
                        control.permission(request.id, false);
                        format!("{REFUSED}: {}", request.summary.trim())
                    }
                    Ok(Some(AgentEvent::ToolCall {
                        name,
                        summary,
                        parent: None,
                        ..
                    })) => match summary.trim() {
                        "" => name,
                        summary => format!("{name}: {summary}"),
                    },
                    Ok(Some(_)) => continue,
                };
                let step = kept(&mut steps, &step);
                if !tell(Message::JobDoing {
                    schedule: id,
                    generation,
                    doing: step,
                }) {
                    break Err("the application closed".to_owned());
                }
            };
            control.shutdown();
            tell(Message::JobFinished {
                schedule: id,
                generation,
                outcome,
                report,
                steps,
            });
        });
        Ok(())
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

    /// A schedule's agent is done, or gave up: keep how it went with the schedule.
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
        self.withdraw(job.token.as_deref());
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
        let who = self
            .board
            .schedules
            .iter()
            .find(|saved| saved.id == schedule)
            .and_then(|saved| self.board.agent(saved.job.as_ref()?.agent))
            .map_or_else(
                || "A scheduled agent".to_owned(),
                |agent| agent.name.clone(),
            );
        if outcome.is_err() && !job.stopped {
            self.notify(
                NoticeLevel::Warn,
                &format!("{who}, run by a schedule: {note}"),
            );
        }
        if let Some(saved) = self.board.schedule_mut(schedule) {
            saved.ran(ScheduleRun {
                report: Some(report).filter(|report| !report.trim().is_empty()),
                steps,
                took_ms: Some(now_ms().saturating_sub(job.since_ms)),
                ..ScheduleRun::noted(job.since_ms, outcome.is_ok(), note)
            });
            self.board_dirty = true;
        }
        self.schedules_dirty = true;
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

    /// Stop a schedule's agent, as the person asked. How far it got is kept when it has gone.
    pub(super) fn stop_job(&mut self, schedule: u64) {
        if let Some(job) = self.jobs.get_mut(&schedule) {
            job.stopped = true;
            job.control.stop();
        }
    }

    /// Stop the agents of schedules that are no longer there, and stop waiting for those
    /// schedules to come due.
    pub(super) fn forget_schedules_gone(&mut self) {
        let schedules = &self.board.schedules;
        let there = |id: &u64| schedules.iter().any(|schedule| schedule.id == *id);
        self.due.retain(|id, _| there(id));
        let gone: Vec<u64> = self.jobs.keys().copied().filter(|id| !there(id)).collect();
        for id in gone {
            if let Some(job) = self.jobs.remove(&id) {
                job.control.stop();
                self.withdraw(job.token.as_deref());
            }
        }
        self.schedules_dirty = true;
    }

    /// The application is closing: its schedules' agents go with it, and each schedule says so.
    pub(super) fn stop_jobs(&mut self) {
        let jobs: Vec<(u64, Job)> = self.jobs.drain().collect();
        for (id, job) in jobs {
            job.control.stop();
            self.withdraw(job.token.as_deref());
            if let Some(saved) = self.board.schedule_mut(id) {
                saved.ran(ScheduleRun {
                    took_ms: Some(now_ms().saturating_sub(job.since_ms)),
                    ..ScheduleRun::noted(
                        job.since_ms,
                        false,
                        "Stopped before it finished: Arbor was closed.".to_owned(),
                    )
                });
                self.board_dirty = true;
                self.schedules_dirty = true;
            }
        }
    }

    /// The schedule's agent as an interface is shown it, while it is at work.
    pub(super) fn running_job(&self, schedule: u64) -> Option<RunningJob> {
        self.jobs.get(&schedule).map(|job| RunningJob {
            since_ms: job.since_ms,
            doing: job.doing.clone(),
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
