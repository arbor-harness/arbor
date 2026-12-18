//! The agents working on one job, as a tree.
//!
//! The root is the agent the person talks to. Below it are the workers it delegates to. Today
//! those are sub-agents running inside the root's own process; agents that run as processes of
//! their own will hang off the same tree.
//!
//! [`AgentTree::apply`] takes every event the root agent reports and routes it to the node it
//! belongs to, so each node has a transcript of its own.

use std::collections::HashMap;

use crate::agent::Role;
use crate::event::{AgentEvent, NoticeLevel, SubagentOutcome};
use crate::transcript::Transcript;

/// Index of a node in its tree. Nodes are never removed, so ids stay valid.
pub type NodeId = usize;

pub const ROOT: NodeId = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    /// A role from the team that has not been given work yet.
    Planned,
    /// Waiting for a message. Only the root idles; workers finish.
    Idle,
    Working,
    Done,
    Failed,
    /// Ended without finishing.
    Stopped,
}

#[derive(Debug)]
pub struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    /// For a worker, the task it was given. For the root or a planned role, its name.
    pub title: String,
    pub role: Option<String>,
    pub model: Option<String>,
    pub state: NodeState,
    /// What it is doing right now.
    pub activity: Option<String>,
    /// What the role is for, when it comes from the team.
    pub description: Option<String>,
    pub tokens: Option<u64>,
    pub tool_uses: Option<u64>,
    pub transcript: Transcript,
}

impl Node {
    fn new(title: impl Into<String>, state: NodeState) -> Self {
        Self {
            parent: None,
            children: Vec::new(),
            title: title.into(),
            role: None,
            model: None,
            state,
            activity: None,
            description: None,
            tokens: None,
            tool_uses: None,
            transcript: Transcript::default(),
        }
    }
}

#[derive(Debug)]
pub struct AgentTree {
    nodes: Vec<Node>,
    /// Sub-agent id (what its events carry as `parent`) -> its node.
    subagents: HashMap<String, NodeId>,
    /// Tool call id -> the node whose transcript shows it.
    tool_owners: HashMap<String, NodeId>,
    /// Permission request id -> the node that is waiting on it.
    request_owners: HashMap<String, NodeId>,
}

impl AgentTree {
    /// A tree with its root and one planned node per role in `team`.
    pub fn new(root_title: impl Into<String>, team: &[Role]) -> Self {
        let mut tree = Self {
            nodes: vec![Node::new(root_title, NodeState::Idle)],
            subagents: HashMap::new(),
            tool_owners: HashMap::new(),
            request_owners: HashMap::new(),
        };
        for role in team {
            let mut node = Node::new(&role.name, NodeState::Planned);
            node.role = Some(role.name.clone());
            node.model = role.model.clone();
            node.description = Some(role.description.clone());
            let at = tree.nodes[ROOT].children.len();
            tree.insert(ROOT, at, node);
        }
        tree
    }

    /// Give this tree a planned node for each role `team` plans that it has none for: its
    /// team was changed, and its conversation goes on.
    pub fn plan_from(&mut self, team: &Self) {
        for &planned in &team.nodes[ROOT].children {
            let from = &team.nodes[planned];
            let known = self.nodes[ROOT]
                .children
                .iter()
                .any(|&child| self.nodes[child].role == from.role);
            if from.state != NodeState::Planned || known {
                continue;
            }
            let mut node = Node::new(&from.title, NodeState::Planned);
            node.role.clone_from(&from.role);
            node.model.clone_from(&from.model);
            node.description.clone_from(&from.description);
            let at = self.nodes[ROOT].children.len();
            self.insert(ROOT, at, node);
        }
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Panics if `id` did not come from this tree.
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    pub fn root(&self) -> &Node {
        &self.nodes[ROOT]
    }

    /// Whether the sub-agent with this id has been heard of before.
    pub fn knows_subagent(&self, id: &str) -> bool {
        self.subagents.contains_key(id)
    }

    /// The node of the sub-agent with this id, if it has been heard of.
    pub fn subagent(&self, id: &str) -> Option<NodeId> {
        self.subagents.get(id).copied()
    }

    /// The node waiting on a permission request, for saying who is asking.
    pub fn request_owner(&self, request_id: &str) -> NodeId {
        self.request_owners.get(request_id).copied().unwrap_or(ROOT)
    }

    /// Whether `node` is blocked on a permission request nobody has answered.
    pub fn awaiting_approval(&self, node: NodeId) -> bool {
        self.request_owners.values().any(|&owner| owner == node)
    }

    /// A message from the person, which always goes to the root agent.
    pub fn push_user(&mut self, text: impl Into<String>) {
        self.nodes[ROOT].transcript.push_user(text);
    }

    /// The root agent's own transcript, for entries that are not agent events.
    pub fn root_transcript(&mut self) -> &mut Transcript {
        &mut self.nodes[ROOT].transcript
    }

    pub fn push_notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.nodes[ROOT].transcript.push_notice(level, text);
    }

    pub fn permission_answered(&mut self, request_id: &str) {
        if let Some(node) = self.request_owners.remove(request_id) {
            self.nodes[node].transcript.permission_answered(request_id);
        }
    }

    /// The root agent is back, with the conversation it had: it waits for a message again.
    pub fn revive(&mut self) {
        self.nodes[ROOT].state = NodeState::Idle;
    }

    /// The root agent's process is gone, and every worker with it.
    pub fn stop(&mut self) {
        for node in &mut self.nodes {
            if node.state == NodeState::Working {
                node.state = NodeState::Stopped;
                node.activity = None;
                node.transcript.settle();
            }
        }
        self.nodes[ROOT].state = NodeState::Stopped;
        self.nodes[ROOT].activity = None;
    }

    pub fn apply(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::SubagentStarted {
                id,
                parent,
                role,
                title,
                task,
                model,
            } => {
                let node = match self.subagents.get(id) {
                    Some(&node) => node,
                    None => {
                        let parent = self.node_for(parent.as_deref());
                        let node = self.place_worker(parent, role.as_deref());
                        self.subagents.insert(id.clone(), node);
                        if let Some(task) = task {
                            self.nodes[node].transcript.push_user(task.clone());
                        }
                        node
                    }
                };
                let node = &mut self.nodes[node];
                node.title = title.clone();
                node.state = NodeState::Working;
                if role.is_some() {
                    node.role = role.clone();
                }
                if model.is_some() {
                    node.model = model.clone();
                }
            }
            AgentEvent::SubagentProgress {
                id,
                activity,
                model,
                tokens,
                tool_uses,
            } => {
                let Some(&node) = self.subagents.get(id) else {
                    return;
                };
                let node = &mut self.nodes[node];
                if activity.is_some() {
                    node.activity = activity.clone();
                }
                if model.is_some() {
                    node.model = model.clone();
                }
                node.tokens = tokens.or(node.tokens);
                node.tool_uses = tool_uses.or(node.tool_uses);
            }
            AgentEvent::SubagentFinished { id, outcome } => {
                let Some(&node) = self.subagents.get(id) else {
                    return;
                };
                let state = match outcome {
                    SubagentOutcome::Completed => NodeState::Done,
                    SubagentOutcome::Failed => NodeState::Failed,
                    SubagentOutcome::Stopped => NodeState::Stopped,
                };
                self.finish(node, state);
            }
            AgentEvent::Text { parent, .. } | AgentEvent::TextDelta { parent, .. } => {
                let node = self.node_for(parent.as_deref());
                self.nodes[node].transcript.apply(event);
            }
            AgentEvent::ToolCall { id, parent, .. } => {
                let node = self.node_for(parent.as_deref());
                self.tool_owners.insert(id.clone(), node);
                self.nodes[node].transcript.apply(event);
            }
            AgentEvent::ToolResult { id, .. } => {
                let node = self.tool_owners.get(id).copied().unwrap_or(ROOT);
                self.nodes[node].transcript.apply(event);
            }
            AgentEvent::PermissionRequest(request) => {
                let node = request
                    .tool_call_id
                    .as_ref()
                    .and_then(|id| self.tool_owners.get(id).copied())
                    .unwrap_or(ROOT);
                self.request_owners.insert(request.id.clone(), node);
                self.nodes[node].transcript.apply(event);
            }
            AgentEvent::PermissionCancelled { id } => {
                let node = self.request_owners.remove(id).unwrap_or(ROOT);
                self.nodes[node].transcript.apply(event);
            }
            AgentEvent::SessionStarted(info) => {
                if info.model.is_some() {
                    self.nodes[ROOT].model = info.model.clone();
                }
            }
            AgentEvent::TurnStarted => self.nodes[ROOT].state = NodeState::Working,
            AgentEvent::Activity(activity) => self.nodes[ROOT].activity = activity.clone(),
            // Of the session as a whole, which keeps them.
            AgentEvent::Background(_) | AgentEvent::Wakeup(_) => {}
            AgentEvent::TurnFinished(_) => {
                let root = &mut self.nodes[ROOT];
                root.state = NodeState::Idle;
                root.activity = None;
                root.transcript.apply(event);
            }
            AgentEvent::Exited { .. } => {
                self.stop();
                self.nodes[ROOT].transcript.apply(event);
            }
            AgentEvent::Notice { .. }
            | AgentEvent::Headline { .. }
            | AgentEvent::SubagentSession { .. }
            | AgentEvent::SubagentUsed { .. }
            | AgentEvent::RateLimit(_) => self.nodes[ROOT].transcript.apply(event),
        }
    }

    /// The node for whatever produced an event: the root, or the sub-agent named by `parent`.
    fn node_for(&mut self, parent: Option<&str>) -> NodeId {
        let Some(id) = parent else {
            return ROOT;
        };
        if let Some(&node) = self.subagents.get(id) {
            return node;
        }
        // Output from a sub-agent that was never announced. It still deserves a place.
        let at = self.nodes[ROOT].children.len();
        let node = self.insert(ROOT, at, Node::new("sub-agent", NodeState::Working));
        self.subagents.insert(id.to_owned(), node);
        node
    }

    /// The node a new worker under `parent` goes in. The first worker of a planned role takes
    /// that role's node; later ones are added beside the others of their role.
    fn place_worker(&mut self, parent: NodeId, role: Option<&str>) -> NodeId {
        let siblings = &self.nodes[parent].children;
        let same_role = |node: &Node| role.is_some() && node.role.as_deref() == role;
        let planned = siblings.iter().copied().find(|&sibling| {
            let node = &self.nodes[sibling];
            node.state == NodeState::Planned && same_role(node)
        });
        if let Some(node) = planned {
            return node;
        }
        let at = siblings
            .iter()
            .rposition(|&sibling| same_role(&self.nodes[sibling]))
            .map_or(siblings.len(), |last| last + 1);
        let mut node = Node::new("sub-agent", NodeState::Working);
        // What the role is for carries over from the team's design.
        node.description = siblings
            .iter()
            .map(|&sibling| &self.nodes[sibling])
            .find(|node| same_role(node))
            .and_then(|node| node.description.clone());
        self.insert(parent, at, node)
    }

    fn insert(&mut self, parent: NodeId, at: usize, mut node: Node) -> NodeId {
        node.parent = Some(parent);
        let id = self.nodes.len();
        self.nodes.push(node);
        self.nodes[parent].children.insert(at, id);
        id
    }

    fn finish(&mut self, node: NodeId, state: NodeState) {
        // Whatever a finished worker had delegated cannot still be running.
        for child in self.nodes[node].children.clone() {
            if self.nodes[child].state == NodeState::Working {
                self.finish(child, NodeState::Stopped);
            }
        }
        let node = &mut self.nodes[node];
        node.state = state;
        node.activity = None;
        node.transcript.settle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{PermissionRequest, TextKind};
    use crate::transcript::{Entry, ToolState};
    use serde_json::json;

    fn role(name: &str, model: &str) -> Role {
        Role {
            name: name.into(),
            description: format!("What {name} is for."),
            instructions: String::new(),
            model: Some(model.into()),
            effort: None,
            runs_on: None,
        }
    }

    fn started(id: &str, parent: Option<&str>, role: &str, title: &str) -> AgentEvent {
        AgentEvent::SubagentStarted {
            id: id.into(),
            parent: parent.map(str::to_owned),
            role: Some(role.into()),
            title: title.into(),
            task: Some(format!("Brief for {title}")),
            model: None,
        }
    }

    fn finished(id: &str, outcome: SubagentOutcome) -> AgentEvent {
        AgentEvent::SubagentFinished {
            id: id.into(),
            outcome,
        }
    }

    fn tool_call(id: &str, parent: Option<&str>) -> AgentEvent {
        AgentEvent::ToolCall {
            id: id.into(),
            name: "Bash".into(),
            summary: "ls".into(),
            input: json!({}),
            parent: parent.map(str::to_owned),
        }
    }

    fn said(item: &str, parent: Option<&str>, text: &str) -> AgentEvent {
        AgentEvent::Text {
            item: item.into(),
            kind: TextKind::Assistant,
            text: text.into(),
            parent: parent.map(str::to_owned),
        }
    }

    /// Titles and states of a node's children, in order.
    fn children(tree: &AgentTree, node: NodeId) -> Vec<(&str, NodeState)> {
        tree.node(node)
            .children
            .iter()
            .map(|&child| (tree.node(child).title.as_str(), tree.node(child).state))
            .collect()
    }

    fn entries(tree: &AgentTree, node: NodeId) -> Vec<&Entry> {
        tree.node(node)
            .transcript
            .items()
            .iter()
            .map(|item| &item.entry)
            .collect()
    }

    #[test]
    fn a_team_starts_out_as_planned_nodes() {
        let tree = AgentTree::new(
            "architect",
            &[role("explorer", "haiku"), role("builder", "sonnet")],
        );
        assert_eq!(tree.root().title, "architect");
        assert_eq!(tree.root().state, NodeState::Idle);
        assert_eq!(
            children(&tree, ROOT),
            [
                ("explorer", NodeState::Planned),
                ("builder", NodeState::Planned)
            ]
        );
        assert_eq!(tree.node(1).model.as_deref(), Some("haiku"));
        assert_eq!(
            tree.node(1).description.as_deref(),
            Some("What explorer is for.")
        );
    }

    #[test]
    fn workers_fill_their_planned_role_then_line_up_beside_it() {
        let mut tree = AgentTree::new(
            "architect",
            &[role("explorer", "haiku"), role("builder", "sonnet")],
        );
        tree.apply(&started("a1", None, "explorer", "Map the parser"));
        assert_eq!(
            children(&tree, ROOT),
            [
                ("Map the parser", NodeState::Working),
                ("builder", NodeState::Planned),
            ]
        );
        // The planned node kept what the team said about the role.
        assert_eq!(tree.node(1).model.as_deref(), Some("haiku"));

        tree.apply(&started("a2", None, "explorer", "Map the lexer"));
        tree.apply(&started("a3", None, "general-purpose", "Something else"));
        assert_eq!(
            children(&tree, ROOT),
            [
                ("Map the parser", NodeState::Working),
                ("Map the lexer", NodeState::Working),
                ("builder", NodeState::Planned),
                ("Something else", NodeState::Working),
            ]
        );
        let lexer = tree.node(ROOT).children[1];
        assert_eq!(
            tree.node(lexer).description.as_deref(),
            Some("What explorer is for.")
        );
    }

    #[test]
    fn each_agent_gets_its_own_transcript() {
        let mut tree = AgentTree::new("architect", &[]);
        tree.push_user("Fix the bug");
        tree.apply(&tool_call("a1", None));
        tree.apply(&started("a1", None, "explorer", "Find the bug"));
        tree.apply(&tool_call("t1", Some("a1")));
        tree.apply(&AgentEvent::ToolResult {
            id: "t1".into(),
            output: "src/lib.rs".into(),
            is_error: false,
        });
        tree.apply(&said("m1", Some("a1"), "It is in src/lib.rs."));
        tree.apply(&said("m2", None, "Found it."));

        let worker = tree.node(ROOT).children[0];
        let root = entries(&tree, ROOT);
        assert_eq!(root.len(), 3, "{root:#?}");
        assert!(matches!(root[0], Entry::User { text, .. } if text == "Fix the bug"));
        assert!(matches!(root[1], Entry::Tool { .. }));
        assert!(matches!(root[2], Entry::Text { text, .. } if text == "Found it."));

        let worker = entries(&tree, worker);
        assert_eq!(worker.len(), 3, "{worker:#?}");
        assert!(matches!(worker[0], Entry::User { text, .. } if text == "Brief for Find the bug"));
        assert!(matches!(
            worker[1],
            Entry::Tool { state: ToolState::Done { output, .. }, .. } if output == "src/lib.rs"
        ));
        assert!(matches!(worker[2], Entry::Text { text, .. } if text == "It is in src/lib.rs."));
    }

    #[test]
    fn workers_can_have_workers() {
        let mut tree = AgentTree::new("architect", &[]);
        tree.apply(&started("a1", None, "builder", "Build it"));
        tree.apply(&started("a2", Some("a1"), "explorer", "Look first"));
        let builder = tree.node(ROOT).children[0];
        assert_eq!(
            children(&tree, builder),
            [("Look first", NodeState::Working)]
        );

        // A finished worker takes whatever it had delegated down with it.
        tree.apply(&finished("a1", SubagentOutcome::Completed));
        assert_eq!(tree.node(builder).state, NodeState::Done);
        assert_eq!(
            children(&tree, builder),
            [("Look first", NodeState::Stopped)]
        );
    }

    #[test]
    fn progress_updates_only_what_it_reports() {
        let mut tree = AgentTree::new("architect", &[]);
        tree.apply(&started("a1", None, "explorer", "Look"));
        let progress =
            |activity: Option<&str>, model: Option<&str>, tokens| AgentEvent::SubagentProgress {
                id: "a1".into(),
                activity: activity.map(str::to_owned),
                model: model.map(str::to_owned),
                tokens,
                tool_uses: None,
            };
        tree.apply(&progress(None, Some("claude-small-1"), None));
        tree.apply(&progress(Some("Reading main.rs"), None, Some(1200)));
        let node = tree.node(1);
        assert_eq!(node.model.as_deref(), Some("claude-small-1"));
        assert_eq!(node.activity.as_deref(), Some("Reading main.rs"));
        assert_eq!(node.tokens, Some(1200));

        tree.apply(&finished("a1", SubagentOutcome::Failed));
        let node = tree.node(1);
        assert_eq!(node.state, NodeState::Failed);
        assert_eq!(node.activity, None);
        assert_eq!(node.tokens, Some(1200));
    }

    #[test]
    fn the_root_follows_turns_and_everything_stops_when_the_process_exits() {
        let mut tree = AgentTree::new("architect", &[role("explorer", "haiku")]);
        tree.apply(&AgentEvent::TurnStarted);
        assert_eq!(tree.root().state, NodeState::Working);
        tree.apply(&started("a1", None, "general-purpose", "Background job"));

        tree.apply(&AgentEvent::Exited { code: Some(0) });
        assert_eq!(tree.root().state, NodeState::Stopped);
        assert_eq!(
            children(&tree, ROOT),
            [
                ("explorer", NodeState::Planned),
                ("Background job", NodeState::Stopped),
            ]
        );
    }

    #[test]
    fn an_approval_shows_on_the_agent_that_asked() {
        let mut tree = AgentTree::new("architect", &[]);
        tree.apply(&started("a1", None, "builder", "Build it"));
        tree.apply(&tool_call("t1", Some("a1")));
        tree.apply(&AgentEvent::PermissionRequest(PermissionRequest {
            id: "req-1".into(),
            tool: "Bash".into(),
            tool_call_id: Some("t1".into()),
            summary: "ls".into(),
            detail: "ls".into(),
        }));
        let builder = tree.node(ROOT).children[0];
        assert_eq!(tree.request_owner("req-1"), builder);
        assert!(matches!(
            entries(&tree, builder)[1],
            Entry::Tool {
                state: ToolState::AwaitingApproval,
                ..
            }
        ));

        tree.permission_answered("req-1");
        assert!(matches!(
            entries(&tree, builder)[1],
            Entry::Tool {
                state: ToolState::Running,
                ..
            }
        ));
    }

    #[test]
    fn output_from_an_unannounced_sub_agent_still_gets_a_node() {
        let mut tree = AgentTree::new("architect", &[]);
        tree.apply(&said("m1", Some("mystery"), "hello"));
        assert_eq!(children(&tree, ROOT), [("sub-agent", NodeState::Working)]);
        assert_eq!(entries(&tree, 1).len(), 1);
    }
}
