//! The order a team works in: stages that follow one another, each with the workers that share
//! it, and a way back from a stage to an earlier one for as long as it finds problems.
//!
//! The workers are the architect's own sub-agents, so the architect is the one who carries the
//! plan out. Two things here make it more than a request. [`brief`] writes the plan down for the
//! architect in the same words whichever CLI it runs in. [`Progress`] watches the workers that
//! are started, which says where in the plan the team is, how often it has gone back, whether
//! the last stage has seen the work as it now stands, and what to tell the architect when it
//! has strayed.

use std::collections::HashMap;

use serde::Serialize;

use crate::agent::{Role, Stage};

/// Why `stages` cannot be used with the workers in `team`, if they cannot.
pub fn problem(stages: &[Stage], team: &[Role]) -> Option<String> {
    let mut placed = HashMap::new();
    for (at, stage) in stages.iter().enumerate() {
        let name = stage.name.trim();
        if name.is_empty() {
            return Some(format!("Stage {} needs a name.", at + 1));
        }
        for worker in &stage.workers {
            if !team.iter().any(|role| role.name == *worker) {
                return Some(format!(
                    "The stage {name:?} lists a worker, {worker:?}, that is not in the team."
                ));
            }
            if let Some(other) = placed.insert(worker, name) {
                return Some(format!(
                    "The worker {worker:?} is in two stages, {other:?} and {name:?}. To use it \
                     again, have a later stage go back."
                ));
            }
        }
        if let Some(back) = stage.back_to
            && back >= at
        {
            return Some(format!(
                "The stage {name:?} can only go back to a stage before it."
            ));
        }
    }
    None
}

/// The plan as the architect is told it. `called` is how a worker is referred to in the CLI the
/// architect runs in. `None` when there are no stages: the architect then decides the order.
pub fn brief(stages: &[Stage], team: &[Role], called: impl Fn(&str) -> String) -> Option<String> {
    if stages.is_empty() {
        return None;
    }
    let mut brief = String::from(
        "The person has laid the work out in stages. Go through them in this order. Give a \
         stage's tasks to that stage's workers, side by side where the tasks do not depend on \
         each other, and check what comes back before the next stage begins. A worker belongs \
         to its stage: do not use it in another. Keep to the stages even when the work looks \
         small enough to do yourself: this is how the person wants it done.\n",
    );
    for (at, stage) in stages.iter().enumerate() {
        let workers = if stage.workers.is_empty() {
            "you do this stage yourself".to_owned()
        } else {
            stage
                .workers
                .iter()
                .map(|worker| called(worker))
                .collect::<Vec<_>>()
                .join(", ")
        };
        brief.push_str(&format!("\n{}. {}: {workers}.", at + 1, stage.name.trim()));
        if let Some(back) = stage.back_to.filter(|back| *back < at) {
            let times = match stage.max_rounds.max(1) {
                1 => "once".to_owned(),
                times => format!("{times} times"),
            };
            brief.push_str(&format!(
                " This stage judges the work so far. If it finds problems, go back to stage {} \
                 ({}) with exactly what it found, and work forward from there again. Go back at \
                 most {times}; if problems remain after that, stop and tell the person what is \
                 left.",
                back + 1,
                stages[back].name.trim(),
            ));
        }
    }
    let spare: Vec<String> = team
        .iter()
        .filter(|role| !stages.iter().any(|stage| stage.workers.contains(&role.name)))
        .map(|role| called(&role.name))
        .collect();
    if !spare.is_empty() {
        brief.push_str(&format!(
            "\n\nNot part of any stage, to use whenever they help: {}.",
            spare.join(", ")
        ));
    }
    if let Some(last) = stages.last().filter(|last| !last.workers.is_empty()) {
        brief.push_str(&format!(
            "\n\nDo not tell the person the work is done until the last stage ({}) has run on \
             the work as it finally stands.",
            last.name.trim()
        ));
    }
    Some(brief)
}

/// Whether a tool with this name changes files, whichever CLI it belongs to. Running a command
/// may change them too, but mostly does not, and cannot be told apart from here.
pub fn changes_files(tool: &str) -> bool {
    matches!(tool, "Write" | "Edit" | "MultiEdit" | "NotebookEdit")
}

/// Where a team is in its plan, as an interface shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanView {
    /// The stage whose workers were started most recently.
    pub current: Option<usize>,
    /// How many times each stage has been begun.
    pub begun: Vec<u32>,
    /// How many times each stage has sent the work back to an earlier one.
    pub went_back: Vec<u32>,
}

/// Whether work the architect has stopped on may go to the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// It may.
    Open,
    /// Not yet: the architect is to be told this first.
    Ask(String),
    /// Not yet: the architect has been told, and has not taken it up so far.
    Waiting,
}

/// How often the architect is reminded of the plan within one request before it is left be. A
/// reminder that did not work the first times will not work the next.
const REMINDERS: u32 = 2;

/// Where a team is in its plan, worked out from the workers it starts.
#[derive(Debug, Default)]
pub struct Progress {
    stages: Vec<Stage>,
    /// Each worker's stage, by the worker's name.
    stage_of: HashMap<String, usize>,
    current: Option<usize>,
    begun: Vec<u32>,
    went_back: Vec<u32>,
    /// Work was done in an earlier stage since the last stage last began.
    unseen: bool,
    /// Something to tell the architect at once, such as that it has gone back too often.
    urgent: Option<String>,
    /// The stages whose limit on going back the architect has already been told it passed.
    warned: Vec<bool>,
    reminded: u32,
    /// The architect has been reminded and has not begun a turn since.
    waiting: bool,
}

impl Progress {
    pub fn new(stages: &[Stage]) -> Self {
        let mut stage_of = HashMap::new();
        for (at, stage) in stages.iter().enumerate() {
            for worker in &stage.workers {
                stage_of.entry(worker.clone()).or_insert(at);
            }
        }
        Self {
            stages: stages.to_vec(),
            stage_of,
            begun: vec![0; stages.len()],
            went_back: vec![0; stages.len()],
            warned: vec![false; stages.len()],
            ..Self::default()
        }
    }

    /// The stages this follows a team through.
    pub fn stages(&self) -> &[Stage] {
        &self.stages
    }

    /// The team's agents were started again with the conversation they had: where they are
    /// in the plan stands, and what they were being reminded of starts over.
    pub fn continued(&mut self) {
        self.waiting = false;
        self.reminded = 0;
        self.urgent = None;
    }

    /// The stage a worker with `role` belongs to.
    pub fn stage_of(&self, role: Option<&str>) -> Option<usize> {
        role.and_then(|role| self.stage_of.get(role).copied())
    }

    pub fn view(&self) -> Option<PlanView> {
        (!self.stages.is_empty()).then(|| PlanView {
            current: self.current,
            begun: self.begun.clone(),
            went_back: self.went_back.clone(),
        })
    }

    /// A worker with `role` was started.
    pub fn worker_started(&mut self, role: Option<&str>) {
        let Some(stage) = self.stage_of(role) else {
            return;
        };
        let last = self.stages.len() - 1;
        if self.current != Some(stage) {
            self.begun[stage] += 1;
            if let Some(from) = self.current.filter(|from| stage < *from) {
                self.went_back[from] += 1;
                let allowed = self.stages[from].max_rounds.max(1);
                if self.went_back[from] > allowed && !self.warned[from] {
                    self.warned[from] = true;
                    self.urgent = Some(format!(
                        "[Sent automatically by Arbor, not typed by the person.] The work has \
                         now gone back from the stage \"{}\" {} times, and the person set a \
                         limit of {allowed}. Do not go back again. Finish what is in hand, then \
                         stop and tell them plainly what is still not right.",
                        self.stages[from].name.trim(),
                        self.went_back[from],
                    ));
                }
            }
            self.current = Some(stage);
        }
        // The last stage has seen the work once it begins after the others' last change to it.
        self.unseen = stage != last;
    }

    /// Files were changed by an agent in `stage`, or by one in no stage: the architect doing
    /// the work itself, or a helper outside the plan. Unless that was the last stage's own
    /// doing, the last stage has not seen the work as it now stands.
    pub fn files_changed(&mut self, stage: Option<usize>) {
        if !self.stages.is_empty() && stage != Some(self.stages.len() - 1) {
            self.unseen = true;
        }
    }

    /// Something the architect should be told straight away, once.
    pub fn urgent(&mut self) -> Option<String> {
        self.urgent.take()
    }

    /// The architect has ended its turn with nothing still running. Whether the work may go to
    /// the person, which it may not while the plan's last stage has not seen it as it stands.
    pub fn handed_over(&mut self) -> Gate {
        let Some(last) = self.stages.last().filter(|last| !last.workers.is_empty()) else {
            return Gate::Open;
        };
        if !self.unseen {
            return Gate::Open;
        }
        if self.waiting {
            return Gate::Waiting;
        }
        if self.reminded >= REMINDERS {
            return Gate::Open;
        }
        self.reminded += 1;
        self.waiting = true;
        Gate::Ask(format!(
            "[Sent automatically by Arbor, not typed by the person.] The plan's last stage, \
             \"{}\" ({}), has not run since work was last done in an earlier stage. Run it now \
             on the work as it stands, deal with what it finds as the plan says, and only then \
             report.",
            last.name.trim(),
            last.workers.join(", "),
        ))
    }

    /// The architect began a turn: it has taken up whatever it was last told.
    pub fn turn_started(&mut self) {
        self.waiting = false;
    }

    /// The person said something: whatever follows is a new request, with its own reminders.
    pub fn person_spoke(&mut self) {
        self.reminded = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(name: &str) -> Role {
        Role {
            name: name.into(),
            description: "Does things.".into(),
            instructions: String::new(),
            model: None,
            effort: None,
            runs_on: None,
        }
    }

    fn stage(name: &str, workers: &[&str]) -> Stage {
        Stage {
            name: name.into(),
            workers: workers.iter().map(|w| (*w).to_owned()).collect(),
            back_to: None,
            max_rounds: 3,
        }
    }

    /// Explore, then build, then a review that sends the work back to building.
    fn plan() -> Vec<Stage> {
        vec![
            stage("Explore", &["explorer"]),
            stage("Build", &["implementer", "tester"]),
            Stage {
                back_to: Some(1),
                max_rounds: 2,
                ..stage("Review", &["reviewer"])
            },
        ]
    }

    fn team() -> Vec<Role> {
        ["explorer", "implementer", "tester", "reviewer", "helper"]
            .map(role)
            .to_vec()
    }

    #[test]
    fn the_architect_is_told_the_order_and_the_way_back() {
        let brief = brief(&plan(), &team(), |name| format!("`{name}`")).unwrap();
        assert!(brief.contains("\n1. Explore: `explorer`."));
        assert!(brief.contains("\n2. Build: `implementer`, `tester`."));
        assert!(brief.contains(
            "\n3. Review: `reviewer`. This stage judges the work so far. If it finds problems, \
             go back to stage 2 (Build)"
        ));
        assert!(brief.contains("Go back at most 2 times"));
        assert!(brief.contains("Not part of any stage, to use whenever they help: `helper`."));
        assert!(brief.contains("until the last stage (Review) has run"));

        // A stage with nobody in it is the architect's own.
        let own = vec![stage("Plan", &[]), stage("Build", &["implementer"])];
        let brief = super::brief(&own, &[role("implementer")], str::to_owned).unwrap();
        assert!(brief.contains("\n1. Plan: you do this stage yourself."));
        assert!(!brief.contains("Not part of any stage"));

        // No stages: nothing is said, and the architect decides the order as before.
        assert_eq!(super::brief(&[], &team(), str::to_owned), None);
    }

    #[test]
    fn a_plan_that_cannot_be_followed_is_refused_with_the_reason() {
        assert_eq!(problem(&plan(), &team()), None);
        assert_eq!(problem(&[], &[]), None);

        let nameless = vec![stage("  ", &[])];
        assert!(problem(&nameless, &team()).unwrap().contains("needs a name"));

        let stranger = vec![stage("Build", &["nobody"])];
        assert!(
            problem(&stranger, &team())
                .unwrap()
                .contains("not in the team")
        );

        let twice = vec![stage("A", &["explorer"]), stage("B", &["explorer"])];
        assert!(problem(&twice, &team()).unwrap().contains("in two stages"));

        let forward = vec![Stage {
            back_to: Some(0),
            ..stage("A", &["explorer"])
        }];
        assert!(
            problem(&forward, &team())
                .unwrap()
                .contains("a stage before it")
        );
    }

    #[test]
    fn progress_follows_the_workers_that_are_started() {
        let mut progress = Progress::new(&plan());
        assert_eq!(progress.view().unwrap().current, None);
        assert_eq!(progress.stage_of(Some("tester")), Some(1));
        assert_eq!(progress.stage_of(Some("helper")), None);
        assert_eq!(progress.stage_of(None), None);

        progress.worker_started(Some("explorer"));
        progress.worker_started(Some("explorer"));
        // One that belongs to no stage changes nothing.
        progress.worker_started(Some("helper"));
        progress.worker_started(Some("implementer"));
        progress.worker_started(Some("tester"));
        progress.worker_started(Some("reviewer"));
        progress.worker_started(Some("implementer"));
        let view = progress.view().unwrap();
        assert_eq!(view.current, Some(1));
        assert_eq!(view.begun, [1, 2, 1], "building began a second time");
        assert_eq!(view.went_back, [0, 0, 1], "sent back by the review");
        assert_eq!(progress.urgent(), None, "which is within what was allowed");

        // A team with no plan has no progress to show.
        assert_eq!(Progress::new(&[]).view(), None);
    }

    #[test]
    fn going_back_more_often_than_allowed_is_called_out_once() {
        let mut progress = Progress::new(&plan());
        for _ in 0..2 {
            progress.worker_started(Some("implementer"));
            progress.worker_started(Some("reviewer"));
        }
        progress.worker_started(Some("implementer"));
        assert_eq!(progress.urgent(), None, "twice was allowed");
        progress.worker_started(Some("reviewer"));
        progress.worker_started(Some("implementer"));
        let told = progress.urgent().expect("a third time was not");
        assert!(told.contains("\"Review\" 3 times"), "{told}");
        assert!(told.contains("limit of 2"), "{told}");
        assert_eq!(progress.urgent(), None, "said once");
        progress.worker_started(Some("reviewer"));
        progress.worker_started(Some("implementer"));
        assert_eq!(progress.urgent(), None, "and not again");
    }

    #[test]
    fn work_the_last_stage_has_not_seen_is_not_handed_over() {
        let mut progress = Progress::new(&plan());
        // Nothing was done by any stage: an answer to a question, say. Nothing to review.
        assert_eq!(progress.handed_over(), Gate::Open);

        progress.worker_started(Some("implementer"));
        let Gate::Ask(told) = progress.handed_over() else {
            panic!("built but not reviewed");
        };
        assert!(told.contains("\"Review\" (reviewer)"), "{told}");
        // Until the architect takes that up, the work stays where it is and nothing is repeated.
        assert_eq!(progress.handed_over(), Gate::Waiting);
        assert_eq!(progress.handed_over(), Gate::Waiting);

        // It takes it up and has the review run: now the work may go to the person.
        progress.turn_started();
        progress.worker_started(Some("reviewer"));
        assert_eq!(progress.handed_over(), Gate::Open);

        // Changed again after the review, and the architect ignores being told: it is reminded
        // only so many times before the person hears from it anyway.
        progress.worker_started(Some("implementer"));
        assert!(matches!(progress.handed_over(), Gate::Ask(_)));
        progress.turn_started();
        assert_eq!(progress.handed_over(), Gate::Open, "reminded as often as it will be");
        progress.person_spoke();
        assert!(
            matches!(progress.handed_over(), Gate::Ask(_)),
            "a new request, new reminders"
        );

        // An architect that makes the change itself, with no worker at all, is held to the
        // last stage just the same.
        let mut progress = Progress::new(&plan());
        progress.files_changed(None);
        assert!(matches!(progress.handed_over(), Gate::Ask(_)));
        progress.turn_started();
        progress.worker_started(Some("reviewer"));
        // What the last stage's own worker changes is the last stage's doing.
        progress.files_changed(Some(2));
        assert_eq!(progress.handed_over(), Gate::Open);
        assert!(changes_files("Write") && changes_files("Edit"));
        assert!(!changes_files("Read") && !changes_files("Bash"));

        // A plan whose last stage is the architect's own cannot be watched, so is not policed.
        let own = vec![stage("Build", &["implementer"]), stage("Wrap up", &[])];
        let mut progress = Progress::new(&own);
        progress.worker_started(Some("implementer"));
        assert_eq!(progress.handed_over(), Gate::Open);
    }
}
