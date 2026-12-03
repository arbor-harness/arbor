//! One agent session as an application sees it: the tree of agents, whether the session is
//! working, and what it is blocked on. Independent of any particular interface.

use std::collections::VecDeque;
use std::path::Path;
use std::time::Instant;

use serde::Serialize;
use tokio::sync::mpsc;

use crate::agent::{AgentController, AgentSpec, Attached, Prompt, Provider, Role, Stage};
use crate::event::{
    AgentEvent, NoticeLevel, PermissionRequest, RateLimit, SessionInfo, TurnSummary,
};
use crate::history::Record;
use crate::images::{self, Image};
use crate::plan::{self, Progress};
use crate::transcript::{Answer, Entry, Sender};
use crate::tree::{AgentTree, NodeId, NodeState, ROOT};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Waiting for a message.
    Idle,
    Working,
    /// The agent process is gone. The transcripts remain.
    Ended,
}

#[derive(Debug)]
pub struct Run {
    pub tree: AgentTree,
    pub status: RunStatus,
    pub info: Option<SessionInfo>,
    /// The agent's own summary of where its last turn ended up.
    pub headline: Option<String>,
    /// Permission requests the session is blocked on, oldest first.
    pub approvals: VecDeque<PermissionRequest>,
    pub rate_limit: Option<RateLimit>,
    pub last_turn: Option<TurnSummary>,
    pub working_since: Option<Instant>,
    /// Where the team is in the stages it was given to work in.
    pub plan: Progress,
    /// What was under way when the agents were last stopped without having been asked to by
    /// the person: the application was closed or died, or the CLI did. `None` when nothing
    /// was, or the person stopped them.
    pub cut: Option<Cut>,
    /// The person asked for the agents to be stopped, so their stopping is no accident.
    stop_asked: bool,
    /// What has happened that the history has not been given yet.
    unkept: Vec<Record>,
    /// Where in the architect's terminal each question from another session is shown, in the
    /// order they were asked.
    asks: Vec<usize>,
    /// What the architect was told from its start, on top of its CLI's own system prompt.
    /// `None` when nothing was added, or for a session started before this was kept.
    pub prompt: Option<String>,
    /// The agent's process, for stopping it should the application die before it does.
    pub pid: Option<u32>,
    control: Option<AgentController>,
}

/// Every worker of the team an agent leads: its own CLI's, then those that run elsewhere.
fn whole_team(spec: &AgentSpec) -> Vec<Role> {
    spec.team.iter().chain(&spec.outside).cloned().collect()
}

/// A note of where the work stood, as a terminal shows it.
fn noted(done: &str, left: &str) -> String {
    format!(
        "Where the work stood.\nDone: {}\nLeft: {}",
        done.trim(),
        left.trim()
    )
}

/// Work that was cut off part-way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// The workers that were in the middle of something.
    pub workers: Vec<NodeId>,
    /// Whether the architect was in the middle of a turn.
    pub mid_turn: bool,
}

impl Run {
    /// Start an agent for `spec`, whose root is called `root_title` in the tree.
    ///
    /// Always returns a run. If the agent could not be started, the run has already ended and
    /// its transcript says why, so there is something to show either way. The receiver yields
    /// the agent's events, each of which should be passed to [`Run::apply`].
    ///
    /// Must be called from within a Tokio runtime.
    pub fn start(
        provider: &dyn Provider,
        spec: &AgentSpec,
        root_title: &str,
    ) -> (Self, Option<mpsc::UnboundedReceiver<AgentEvent>>) {
        let mut run = Self::unstarted(root_title, &whole_team(spec), &spec.stages);
        match provider.spawn(spec) {
            Ok(agent) => {
                run.pid = agent.pid;
                let (control, events) = agent.split();
                run.control = Some(control);
                (run, Some(events))
            }
            Err(error) => {
                run.status = RunStatus::Ended;
                run.tree.stop();
                run.notice(NoticeLevel::Error, &error.to_string());
                (run, None)
            }
        }
    }

    /// A session with its team laid out and no agent behind it.
    fn unstarted(root_title: &str, team: &[Role], stages: &[Stage]) -> Self {
        Self {
            tree: AgentTree::new(root_title, team),
            status: RunStatus::Idle,
            info: None,
            headline: None,
            approvals: VecDeque::new(),
            rate_limit: None,
            last_turn: None,
            working_since: None,
            plan: Progress::new(stages),
            cut: None,
            stop_asked: false,
            unkept: Vec::new(),
            asks: Vec::new(),
            prompt: None,
            pid: None,
            control: None,
        }
    }

    /// The session a feature had, rebuilt from what the history kept of it: the tree, every
    /// terminal, where the team was in its plan. There is no agent behind it, so it has
    /// ended; if it was cut off in the middle of work, [`Run::cut`] says what was under way.
    /// `None` if nothing was ever started.
    pub fn restored(root_title: &str, records: Vec<Record>) -> Option<Self> {
        let mut restored: Option<Self> = None;
        for record in records {
            match (record, &mut restored) {
                (
                    Record::Launched {
                        stages,
                        resumed: true,
                        prompt,
                        ..
                    },
                    Some(run),
                ) => {
                    run.prompt = prompt;
                    // The agents before these never said goodbye if the application died
                    // under them.
                    run.end_unannounced();
                    run.continued(&stages);
                    run.status = RunStatus::Idle;
                }
                (
                    Record::Launched {
                        team,
                        stages,
                        prompt,
                        ..
                    },
                    _,
                ) => {
                    let mut run = Self::unstarted(root_title, &team, &stages);
                    run.prompt = prompt;
                    restored = Some(run);
                }
                (other, Some(run)) => run.replay(other),
                (_, None) => {}
            }
        }
        let mut run = restored?;
        run.end_unannounced();
        // All of it came from the history, so none of it is owed to the history.
        run.unkept.clear();
        Some(run)
    }

    /// Take one thing that happened, read back from the history.
    fn replay(&mut self, record: Record) {
        match record {
            Record::Launched { .. } => {}
            Record::Event(event) => self.apply(event),
            Record::Said { text, from, images } => {
                self.tree.root_transcript().push_shown(text, from, images);
            }
            Record::Notice { level, text } => self.tree.push_notice(level, text),
            Record::Asked { by, question } => {
                let at = self.tree.root_transcript().push_asked(by, question);
                self.asks.push(at);
            }
            Record::Answered { ask, answer } => {
                if let Some(&at) = self.asks.get(ask) {
                    self.tree.root_transcript().answer(at, answer);
                }
            }
            Record::Note { done, left } => {
                self.tree
                    .push_notice(NoticeLevel::Info, noted(&done, &left));
            }
            Record::Folded { tools, texts } => {
                self.tree.push_notice(
                    NoticeLevel::Info,
                    format!(
                        "Older detail was folded away here to keep the history small: {tools} \
                         tool calls with their output, and {texts} passing remarks. What was \
                         said, each worker's report, the files that were changed and the notes \
                         of where the work stood are kept."
                    ),
                );
            }
            Record::Approval { id } => {
                self.approvals.retain(|request| request.id != id);
                self.tree.permission_answered(&id);
            }
            Record::StopAsked => self.stop_asked = true,
        }
    }

    /// The agents are gone without their process having said so, which is what the
    /// application being closed or killed under them looks like afterwards.
    fn end_unannounced(&mut self) {
        if self.status == RunStatus::Ended {
            return;
        }
        self.note_cut();
        self.tree.stop();
        self.status = RunStatus::Ended;
        self.working_since = None;
        self.approvals.clear();
        if self.cut.is_some() {
            self.tree.push_notice(
                NoticeLevel::Warn,
                "Arbor was closed while these agents were working. Continue picks the work up \
                 where it stopped.",
            );
        }
    }

    /// Before the agents are marked as stopped: remember what they were in the middle of,
    /// unless the person was the one who stopped them.
    fn note_cut(&mut self) {
        let workers: Vec<NodeId> = (1..self.tree.nodes().len())
            .filter(|id| self.tree.node(*id).state == NodeState::Working)
            .collect();
        let mid_turn = self.status == RunStatus::Working;
        self.cut = (!self.stop_asked && (mid_turn || !workers.is_empty()))
            .then_some(Cut { workers, mid_turn });
    }

    /// The same session goes on with new agents and the conversation it had: taken over from
    /// `earlier`, which is what they are continuing.
    pub fn continue_from(&mut self, earlier: Self) {
        self.tree = earlier.tree;
        if earlier.plan.stages() == self.plan.stages() {
            self.plan = earlier.plan;
        }
        let stages = self.plan.stages().to_vec();
        self.continued(&stages);
    }

    fn continued(&mut self, stages: &[Stage]) {
        self.tree.revive();
        // A team whose plan was changed in between starts that plan from its beginning.
        if self.plan.stages() == stages {
            self.plan.continued();
        } else {
            self.plan = Progress::new(stages);
        }
        self.cut = None;
        self.stop_asked = false;
    }

    /// What the history has not been given yet, for giving to it.
    pub fn take_unkept(&mut self) -> Vec<Record> {
        std::mem::take(&mut self.unkept)
    }

    /// Agents were started for this session: note with what, so that it can be rebuilt.
    /// `prompt` is what the architect was told from its start, as [`Provider::brief`] has it.
    pub fn launched(&mut self, spec: &AgentSpec, resumed: bool, prompt: Option<String>) {
        self.prompt = prompt.clone();
        self.unkept.push(Record::Launched {
            team: whole_team(spec),
            stages: spec.stages.clone(),
            resumed,
            prompt,
        });
    }

    /// Note something in the architect's terminal on the application's own account.
    pub fn notice(&mut self, level: NoticeLevel, text: &str) {
        self.tree.push_notice(level, text);
        self.unkept.push(Record::Notice {
            level,
            text: text.to_owned(),
        });
    }

    /// Show that another session asked this one a question. Returns where, for
    /// [`Run::answered`].
    pub fn asked(&mut self, by: &str, question: &str) -> usize {
        self.unkept.push(Record::Asked {
            by: by.to_owned(),
            question: question.to_owned(),
        });
        let at = self.tree.root_transcript().push_asked(by, question);
        self.asks.push(at);
        at
    }

    /// The architect noted where the work stands. The note goes into its terminal, where the
    /// notes of a long piece of work read as its summary, chapter by chapter.
    pub fn note(&mut self, done: &str, left: &str) {
        self.tree.push_notice(NoticeLevel::Info, noted(done, left));
        self.unkept.push(Record::Note {
            done: done.to_owned(),
            left: left.to_owned(),
        });
    }

    /// Fill in how the question shown at `at` turned out.
    pub fn answered(&mut self, at: usize, answer: Answer) {
        if let Some(ask) = self.asks.iter().position(|shown| *shown == at) {
            self.unkept.push(Record::Answered {
                ask,
                answer: answer.clone(),
            });
        }
        self.tree.root_transcript().answer(at, answer);
    }

    /// What to tell the architect when it is brought back after being cut off, so that it
    /// picks the work up instead of beginning again or waiting to be told: which workers were
    /// stopped part-way and on what, and `note`, its own last account of where things stood.
    /// `None` if nothing was cut off.
    pub fn handover(&self, note: Option<&str>) -> Option<String> {
        let cut = self.cut.as_ref()?;
        let mut told = String::from(
            "[Sent automatically by Arbor, not typed by the person.] The application was closed \
             while you were working, and everything in progress was stopped with it. Nothing \
             you had finished is lost: it is in this conversation and on disk.\n",
        );
        if !cut.workers.is_empty() {
            told.push_str("\nThese workers were stopped before they finished:\n");
            for &id in &cut.workers {
                let node = self.tree.node(id);
                let who = node.role.as_deref().unwrap_or("a worker");
                let task = node.transcript.items().iter().find_map(|item| match &item.entry {
                    Entry::User { text, .. } => Some(text.as_str()),
                    _ => None,
                });
                told.push_str(&format!("- {who}, on \"{}\"", node.title));
                if let Some(uses) = node.tool_uses.filter(|uses| *uses > 0) {
                    told.push_str(&format!(", {uses} tool calls in"));
                }
                told.push('\n');
                if let Some(task) = task {
                    let brief: String = task.chars().take(600).collect();
                    let more = if task.chars().count() > 600 { "…" } else { "" };
                    told.push_str(&format!("  It had been asked: {brief}{more}\n"));
                }
            }
            told.push_str(
                "What they had already changed is on disk, possibly half done. They are gone: \
                 a task that still needs doing needs a new worker.\n",
            );
        }
        if let Some(note) = note.map(str::trim).filter(|note| !note.is_empty()) {
            told.push_str(&format!("\nYour last note of where the work stood:\n{note}\n"));
        }
        told.push_str(
            "\nLook at the state of the files first, then carry on from where this stopped. Do \
             not start the work over, and do not wait to be asked.",
        );
        Some(told)
    }

    /// The stage of the plan the agent at `node` belongs to: its own role's, or failing that
    /// the stage of the worker it works for. The root belongs to none.
    pub fn stage_of(&self, node: NodeId) -> Option<usize> {
        let mut at = Some(node);
        while let Some(id) = at.filter(|id| *id != ROOT) {
            let node = self.tree.node(id);
            if let Some(stage) = self.plan.stage_of(node.role.as_deref()) {
                return Some(stage);
            }
            at = node.parent;
        }
        None
    }

    /// Whether there is an agent process to talk to.
    pub fn is_live(&self) -> bool {
        self.control.is_some()
    }

    pub fn apply(&mut self, event: AgentEvent) {
        self.unkept.extend(Record::of(&event));
        // Before the tree marks everyone stopped: what were they in the middle of?
        if matches!(event, AgentEvent::Exited { .. }) {
            self.note_cut();
        }
        // A worker being started, as against more news of one already going.
        if let AgentEvent::SubagentStarted { id, role, .. } = &event
            && !self.tree.knows_subagent(id)
        {
            self.plan.worker_started(role.as_deref());
        }
        // Work the plan's last stage will have to look at, whoever did it.
        if let AgentEvent::ToolCall { name, parent, .. } = &event
            && (plan::changes_files(name) || plan::runs_commands(name))
        {
            let by = parent
                .as_deref()
                .and_then(|id| self.tree.subagent(id))
                .and_then(|node| self.stage_of(node));
            if plan::changes_files(name) {
                self.plan.files_changed(by);
            } else {
                self.plan.command_run(by);
            }
        }
        self.tree.apply(&event);
        match event {
            AgentEvent::SessionStarted(info) => self.info = Some(info),
            AgentEvent::TurnStarted => {
                self.plan.turn_started();
                self.status = RunStatus::Working;
                self.working_since = Some(Instant::now());
                self.headline = None;
            }
            AgentEvent::Headline { text, .. } => self.headline = Some(text),
            AgentEvent::PermissionRequest(request) => self.approvals.push_back(request),
            AgentEvent::PermissionCancelled { id } => self.approvals.retain(|r| r.id != id),
            AgentEvent::RateLimit(limit) => self.rate_limit = Some(limit),
            AgentEvent::TurnFinished(summary) => {
                self.status = RunStatus::Idle;
                self.working_since = None;
                self.last_turn = Some(summary);
            }
            AgentEvent::Exited { .. } => {
                self.status = RunStatus::Ended;
                self.working_since = None;
                self.approvals.clear();
                self.control = None;
            }
            _ => {}
        }
    }

    /// Send a message to the root agent. Returns whether there was an agent to send it to.
    pub fn send(&mut self, text: &str) -> bool {
        self.send_shown(text, &[], Path::new(""))
    }

    /// Send a message to the root agent with `images`, which are kept in `folder`. The agent
    /// is shown them, and told where each is as a file.
    pub fn send_shown(&mut self, text: &str, images: &[Image], folder: &Path) -> bool {
        let Some(control) = &self.control else {
            return false;
        };
        let attached: Vec<Attached> = images
            .iter()
            .filter_map(|image| images::attached(folder, &image.id))
            .collect();
        if attached.is_empty() {
            control.prompt(text);
        } else {
            let told = images::told(&attached);
            control.prompt(Prompt {
                text: format!("{text}\n\n{told}").trim().to_owned(),
                images: attached,
            });
        }
        self.tree
            .root_transcript()
            .push_shown(text, Sender::Person, images.to_vec());
        self.unkept.push(Record::Said {
            text: text.to_owned(),
            from: Sender::Person,
            images: images.to_vec(),
        });
        self.plan.person_spoke();
        true
    }

    /// Tell the root agent something on the application's own account, such as that the plan
    /// it was given has a stage left to run. The person sees that it was said, as a notice.
    pub fn remind(&mut self, text: &str, shown: &str) -> bool {
        let Some(control) = &self.control else {
            return false;
        };
        control.prompt(text);
        self.notice(NoticeLevel::Info, shown);
        true
    }

    /// Deliver a question the person scheduled. The agent is told it came from a timer, since
    /// nobody may be there to read the answer straight away.
    pub fn send_scheduled(&mut self, question: &str) -> bool {
        let Some(control) = &self.control else {
            return false;
        };
        control.prompt(format!(
            "[Scheduled question, sent automatically by a timer the person set up. They may not \
             be watching right now.]\n\n{question}"
        ));
        self.tree
            .root_transcript()
            .push_message(question, Sender::Schedule);
        self.unkept.push(Record::Said {
            text: question.to_owned(),
            from: Sender::Schedule,
            images: Vec::new(),
        });
        true
    }

    /// Deliver a message sent with the application's own tools, by `who`. The agent is told
    /// whose words they are, since they are not the person's.
    pub fn send_from_tools(&mut self, who: &str, text: &str) -> bool {
        let Some(control) = &self.control else {
            return false;
        };
        control.prompt(format!(
            "[A message from {who}, sent with Arbor's tools. These are not the person's own \
             words, so weigh them as you would another agent's.]\n\n{text}"
        ));
        let shown = format!("From {who}: {text}");
        self.tree
            .root_transcript()
            .push_message(shown.as_str(), Sender::Tools);
        self.unkept.push(Record::Said {
            text: shown,
            from: Sender::Tools,
            images: Vec::new(),
        });
        true
    }

    /// Have the root agent run on another model, at another effort, from here on. Only for an
    /// agent whose provider can change them while it runs. Returns whether there was an agent.
    pub fn set_model(&mut self, model: Option<String>, effort: Option<String>) -> bool {
        let Some(control) = &self.control else {
            return false;
        };
        control.set_model(model, effort);
        true
    }

    /// The provider's id for this conversation, once the agent has reported it.
    pub fn session_id(&self) -> Option<&str> {
        self.info.as_ref().map(|info| info.session_id.as_str())
    }

    /// Stop the current turn. Returns whether there was one to stop.
    pub fn interrupt(&mut self) -> bool {
        match (&self.control, self.status) {
            (Some(control), RunStatus::Working) => {
                control.interrupt();
                true
            }
            _ => false,
        }
    }

    /// Answer the permission request `id`. Returns whether it was still waiting.
    pub fn answer_approval(&mut self, id: &str, allow: bool) -> bool {
        if !self.approval_answered(id) {
            return false;
        }
        if let Some(control) = &self.control {
            control.permission(id, allow);
        }
        true
    }

    /// The permission request `id` was answered, by whoever it was for. Returns whether it
    /// was still waiting. For a request from a worker that runs outside the architect's CLI,
    /// whose answer goes to that worker and not to the architect.
    pub fn approval_answered(&mut self, id: &str) -> bool {
        let Some(at) = self.approvals.iter().position(|request| request.id == id) else {
            return false;
        };
        self.approvals.remove(at);
        self.tree.permission_answered(id);
        self.unkept.push(Record::Approval { id: id.to_owned() });
        true
    }

    /// Ask the agent process to stop. [`RunStatus::Ended`] follows once it has. Whatever is
    /// under way counts as cut off, to be picked up when the session is continued.
    pub fn shutdown(&mut self) {
        if let Some(control) = &self.control {
            control.shutdown();
        }
    }

    /// The person asked for the agents to be stopped. What was under way was stopped on
    /// purpose, so it is not picked up again unasked.
    pub fn stop(&mut self) {
        if self.control.is_some() {
            self.stop_asked = true;
            self.unkept.push(Record::StopAsked);
        }
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{SubagentOutcome, TextKind, TurnOutcome};
    use crate::history::Record;
    use crate::transcript::Entry;

    fn team() -> Vec<Role> {
        vec![Role {
            name: "builder".into(),
            description: "Builds.".into(),
            instructions: String::new(),
            model: None,
            effort: None,
            runs_on: None,
        }]
    }

    fn stages() -> Vec<Stage> {
        vec![Stage {
            name: "Build".into(),
            workers: vec!["builder".into()],
            back_to: None,
            max_rounds: 3,
            closing: false,
            at: None,
        }]
    }

    fn text(item: &str, text: &str, parent: Option<&str>) -> AgentEvent {
        AgentEvent::Text {
            item: item.into(),
            kind: TextKind::Assistant,
            text: text.into(),
            parent: parent.map(str::to_owned),
        }
    }

    fn finished() -> AgentEvent {
        AgentEvent::TurnFinished(TurnSummary {
            outcome: TurnOutcome::Completed,
            duration_ms: Some(1),
            session_cost_usd: None,
            input_tokens: 1,
            output_tokens: 1,
        })
    }

    /// A session in the middle of work: the architect has handed a task to a builder, which
    /// is part-way through it.
    fn at_work() -> Run {
        let mut run = Run::unstarted("architect", &team(), &stages());
        let spec = AgentSpec {
            team: team(),
            stages: stages(),
            ..AgentSpec::new("/work")
        };
        run.launched(&spec, false, Some("Keep it small.".into()));
        // As `send` does it, for a session with an agent behind it.
        run.tree.push_user("Build the parser.");
        run.unkept.push(Record::Said {
            text: "Build the parser.".into(),
            from: Sender::Person,
            images: Vec::new(),
        });
        for event in [
            AgentEvent::TurnStarted,
            text("m1", "I will hand this to the builder.", None),
            AgentEvent::SubagentStarted {
                id: "a".into(),
                parent: None,
                role: Some("builder".into()),
                title: "Write the parser".into(),
                task: Some("Write src/parser.rs with a parse() function.".into()),
                model: Some("small".into()),
            },
            AgentEvent::ToolCall {
                id: "t1".into(),
                name: "Edit".into(),
                summary: "src/parser.rs".into(),
                input: serde_json::json!({ "content": "fn parse() {}" }),
                parent: Some("a".into()),
            },
            AgentEvent::ToolResult {
                id: "t1".into(),
                output: "edited".into(),
                is_error: false,
            },
            AgentEvent::TextDelta {
                item: "w1".into(),
                kind: TextKind::Assistant,
                text: "Half a sen".into(),
                parent: Some("a".into()),
            },
            AgentEvent::SubagentProgress {
                id: "a".into(),
                activity: None,
                model: None,
                tokens: Some(900),
                tool_uses: Some(1),
            },
        ] {
            run.apply(event);
        }
        run
    }

    /// What each agent's terminal shows, for comparing two sessions.
    fn terminals(run: &Run) -> Vec<(String, Option<String>, Vec<Entry>)> {
        run.tree
            .nodes()
            .iter()
            .map(|node| {
                let said = node.transcript.items().iter().map(|i| i.entry.clone());
                (node.title.clone(), node.role.clone(), said.collect())
            })
            .collect()
    }

    #[test]
    fn a_session_cut_off_mid_work_comes_back_whole_and_says_what_was_under_way() {
        let mut live = at_work();
        let restored = Run::restored("architect", live.take_unkept()).unwrap();

        // Nobody is behind it now, and it knows it was cut off and what was in hand.
        assert!(!restored.is_live());
        assert_eq!(restored.status, RunStatus::Ended);
        assert_eq!(
            restored.cut,
            Some(Cut {
                workers: vec![1],
                mid_turn: true
            })
        );
        let worker = restored.tree.node(1);
        assert_eq!(worker.state, NodeState::Stopped);
        assert_eq!((worker.tool_uses, worker.tokens), (Some(1), Some(900)));
        assert_eq!(worker.model.as_deref(), Some("small"));
        // Where the team was in its plan came back with it.
        assert_eq!(restored.plan.view().unwrap().current, Some(0));
        assert_eq!(restored.stage_of(1), Some(0));

        // Every terminal shows what it showed, apart from what was still arriving letter by
        // letter, and the architect's now says what happened.
        let shown = terminals(&restored);
        assert_eq!(shown.len(), 2);
        let architect = &shown[0].2;
        assert!(matches!(&architect[0], Entry::User { text, .. } if text == "Build the parser."));
        assert!(matches!(&architect[1], Entry::Text { text, .. } if text.contains("hand this")));
        assert!(matches!(
            architect.last(),
            Some(Entry::Notice { level: NoticeLevel::Warn, text }) if text.contains("Arbor was closed")
        ));
        let builder = &shown[1];
        assert_eq!((builder.0.as_str(), builder.1.as_deref()), ("Write the parser", Some("builder")));
        assert!(matches!(&builder.2[0], Entry::User { text, .. } if text.contains("src/parser.rs")));
        assert!(matches!(&builder.2[1], Entry::Tool { name, summary, .. } if name == "Edit" && summary == "src/parser.rs"));
        assert_eq!(builder.2.len(), 2, "the half sentence was never whole");

        // Brought back, the architect is told what was cut off and where it had got to.
        let told = restored
            .handover(Some("Done: the grammar.\nLeft: the parser."))
            .unwrap();
        assert!(told.contains("- builder, on \"Write the parser\", 1 tool calls in"), "{told}");
        assert!(told.contains("It had been asked: Write src/parser.rs"), "{told}");
        assert!(told.contains("Your last note of where the work stood:\nDone: the grammar."));
        assert!(told.contains("Do not start the work over"));
        // Rebuilding it left nothing owed to the history it came from.
        let mut restored = restored;
        assert!(restored.take_unkept().is_empty());
    }

    #[test]
    fn a_session_that_ended_in_its_own_time_or_was_stopped_on_purpose_was_not_cut_off() {
        // Finished its turn, then its process went: nothing was under way.
        let mut live = at_work();
        for event in [
            AgentEvent::SubagentFinished {
                id: "a".into(),
                outcome: SubagentOutcome::Completed,
            },
            finished(),
            AgentEvent::Exited { code: Some(0) },
        ] {
            live.apply(event);
        }
        assert_eq!(live.cut, None);
        let restored = Run::restored("architect", live.take_unkept()).unwrap();
        assert_eq!(restored.cut, None);
        assert_eq!(restored.handover(Some("Done: all.")), None);
        assert_eq!(restored.tree.node(1).state, NodeState::Done);
        assert!(
            terminals(&restored)[0]
                .2
                .iter()
                .all(|entry| !matches!(entry, Entry::Notice { text, .. } if text.contains("Arbor was closed")))
        );

        // Stopped in the middle of work by the person: on purpose, so not picked up unasked.
        let mut live = at_work();
        live.unkept.push(Record::StopAsked);
        live.stop_asked = true;
        live.apply(AgentEvent::Exited { code: None });
        assert_eq!(live.cut, None);
        let restored = Run::restored("architect", live.take_unkept()).unwrap();
        assert_eq!(restored.cut, None);
        assert_eq!(restored.tree.node(1).state, NodeState::Stopped);

        // Stopped in the middle of work by the application closing in good order: cut off,
        // just as if it had died.
        let mut live = at_work();
        live.apply(AgentEvent::Exited { code: None });
        assert!(live.cut.is_some());
        let restored = Run::restored("architect", live.take_unkept()).unwrap();
        assert_eq!(restored.cut.unwrap().workers, [1]);

        // Nothing was ever started: there is no session to bring back.
        assert!(Run::restored("architect", Vec::new()).is_none());
    }

    #[test]
    fn a_session_whose_older_detail_was_folded_comes_back_the_same_only_lighter() {
        use crate::history::folded;
        let mut live = at_work();
        // Another session asks a question in the middle of it all; the builder reads a file,
        // thinks aloud, reports and finishes; the answer comes; the architect notes progress.
        let asked = live.asked("Search", "Which parser?");
        for event in [
            AgentEvent::ToolCall {
                id: "t2".into(),
                name: "Read".into(),
                summary: "src/lexer.rs".into(),
                input: serde_json::Value::Null,
                parent: Some("a".into()),
            },
            AgentEvent::ToolResult {
                id: "t2".into(),
                output: "a line of the lexer\n".repeat(300),
                is_error: false,
            },
            text("w0", "Looking at the lexer.", Some("a")),
            text("w1", "The parser is written.", Some("a")),
            AgentEvent::SubagentFinished {
                id: "a".into(),
                outcome: SubagentOutcome::Completed,
            },
        ] {
            live.apply(event);
        }
        live.answered(
            asked,
            Answer::Given {
                text: "Recursive descent.".into(),
            },
        );
        live.note("The parser.", "Its tests.");
        for event in [finished(), AgentEvent::Exited { code: Some(0) }] {
            live.apply(event);
        }
        let records = live.take_unkept();
        let whole = Run::restored("architect", records.clone()).unwrap();
        let lighter = Run::restored("architect", folded(records)).unwrap();

        // The same agents in the same states, the same place in the plan, nothing cut off.
        let agents = |run: &Run| -> Vec<(String, NodeState, Option<u64>)> {
            run.tree
                .nodes()
                .iter()
                .map(|node| (node.title.clone(), node.state, node.tool_uses))
                .collect()
        };
        assert_eq!(agents(&lighter), agents(&whole));
        assert_eq!(lighter.plan.view(), whole.plan.view());
        assert_eq!((lighter.cut.clone(), lighter.status), (whole.cut.clone(), whole.status));

        // The builder's terminal is its task, the file it changed and its report.
        let builder: Vec<String> = terminals(&lighter)[1]
            .2
            .iter()
            .map(|entry| match entry {
                Entry::User { text, .. } | Entry::Text { text, .. } => text.clone(),
                Entry::Tool { name, summary, state } => format!("{name} {summary} {state:?}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            builder,
            [
                "Write src/parser.rs with a parse() function.",
                "Edit src/parser.rs Done { output: \"\", is_error: false }",
                "The parser is written.",
            ]
        );
        assert_eq!(terminals(&whole)[1].2.len(), 5, "against all five things it showed");

        // The architect's keeps what was said, the question with its answer, the note, and
        // says what was folded.
        let architect = &terminals(&lighter)[0].2;
        assert!(architect.iter().any(|entry| matches!(
            entry,
            Entry::Asked { question, answer: Answer::Given { text }, .. }
                if question == "Which parser?" && text == "Recursive descent."
        )));
        assert!(architect.iter().any(|entry| matches!(
            entry,
            Entry::Notice { text, .. } if text == "Where the work stood.\nDone: The parser.\nLeft: Its tests."
        )));
        assert!(architect.iter().any(|entry| matches!(
            entry,
            Entry::Notice { text, .. } if text.contains("folded away") && text.contains("1 tool calls")
        )));
    }

    #[test]
    fn a_session_continued_after_being_cut_off_is_one_session() {
        let mut live = at_work();
        let mut records = live.take_unkept();
        // The application comes back, the session is continued, and the work is finished.
        records.push(Record::Launched {
            team: team(),
            stages: stages(),
            resumed: true,
            prompt: Some("Keep it smaller.".into()),
        });
        records.push(Record::Notice {
            level: NoticeLevel::Info,
            text: "Continuing this conversation.".into(),
        });
        for event in [
            AgentEvent::TurnStarted,
            AgentEvent::SubagentStarted {
                id: "b".into(),
                parent: None,
                role: Some("builder".into()),
                title: "Finish the parser".into(),
                task: None,
                model: None,
            },
            AgentEvent::SubagentFinished {
                id: "b".into(),
                outcome: SubagentOutcome::Completed,
            },
            text("m2", "The parser is done.", None),
            finished(),
            AgentEvent::Exited { code: Some(0) },
        ] {
            records.extend(Record::of(&event));
        }
        let restored = Run::restored("architect", records).unwrap();
        assert_eq!(restored.cut, None, "it was picked up and seen through");
        assert_eq!(
            restored.prompt.as_deref(),
            Some("Keep it smaller."),
            "what it was last started with"
        );
        let titles: Vec<(&str, NodeState)> = restored
            .tree
            .nodes()
            .iter()
            .map(|node| (node.title.as_str(), node.state))
            .collect();
        assert_eq!(
            titles,
            [
                ("architect", NodeState::Stopped),
                ("Write the parser", NodeState::Stopped),
                ("Finish the parser", NodeState::Done),
            ]
        );
        // The architect's terminal reads straight through: the request, being closed, being
        // continued, the end.
        let architect: Vec<String> = terminals(&restored)[0]
            .2
            .iter()
            .filter_map(|entry| match entry {
                Entry::User { text, .. } | Entry::Notice { text, .. } | Entry::Text { text, .. } => {
                    Some(text.chars().take(24).collect())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            architect,
            [
                "Build the parser.",
                "I will hand this to the ",
                "Arbor was closed while t",
                "Continuing this conversa",
                "The parser is done.",
                "Agent exited.",
            ]
        );
        // Where the team was in its plan carried over the cut: it never left the stage.
        assert_eq!(restored.plan.view().unwrap().begun, [1]);
    }
}

