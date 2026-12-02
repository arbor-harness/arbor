//! One agent session as an application sees it: the tree of agents, whether the session is
//! working, and what it is blocked on. Independent of any particular interface.

use std::collections::VecDeque;
use std::time::Instant;

use serde::Serialize;
use tokio::sync::mpsc;

use crate::agent::{AgentController, AgentSpec, Provider};
use crate::event::{
    AgentEvent, NoticeLevel, PermissionRequest, RateLimit, SessionInfo, TurnSummary,
};
use crate::plan::{self, Progress};
use crate::transcript::Sender;
use crate::tree::{AgentTree, NodeId, ROOT};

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
    control: Option<AgentController>,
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
        let mut run = Self {
            tree: AgentTree::new(root_title, &spec.team),
            status: RunStatus::Idle,
            info: None,
            headline: None,
            approvals: VecDeque::new(),
            rate_limit: None,
            last_turn: None,
            working_since: None,
            plan: Progress::new(&spec.stages),
            control: None,
        };
        match provider.spawn(spec) {
            Ok(agent) => {
                let (control, events) = agent.split();
                run.control = Some(control);
                (run, Some(events))
            }
            Err(error) => {
                run.status = RunStatus::Ended;
                run.tree.stop();
                run.tree.push_notice(NoticeLevel::Error, error.to_string());
                (run, None)
            }
        }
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
        // A worker being started, as against more news of one already going.
        if let AgentEvent::SubagentStarted { id, role, .. } = &event
            && !self.tree.knows_subagent(id)
        {
            self.plan.worker_started(role.as_deref());
        }
        // Work the plan's last stage will have to look at, whoever did it.
        if let AgentEvent::ToolCall { name, parent, .. } = &event
            && plan::changes_files(name)
        {
            let by = parent
                .as_deref()
                .and_then(|id| self.tree.subagent(id))
                .and_then(|node| self.stage_of(node));
            self.plan.files_changed(by);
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
        let Some(control) = &self.control else {
            return false;
        };
        control.prompt(text);
        self.tree.push_user(text);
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
        self.tree.push_notice(NoticeLevel::Info, shown);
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
        let Some(at) = self.approvals.iter().position(|request| request.id == id) else {
            return false;
        };
        self.approvals.remove(at);
        if let Some(control) = &self.control {
            control.permission(id, allow);
        }
        self.tree.permission_answered(id);
        true
    }

    /// Ask the agent process to stop. [`RunStatus::Ended`] follows once it has.
    pub fn shutdown(&mut self) {
        if let Some(control) = &self.control {
            control.shutdown();
        }
    }
}
